// SuperCI for Windows' window: its pages (This PC, Recent jobs, Resources, Images & cache, Workspaces, General) drawn
// from what the native library says, every two seconds; closing it leaves SuperCI in the tray.
using System.Diagnostics;
using System.Text.Json.Nodes;
using Microsoft.UI.Text;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.AppLifecycle;

namespace SuperCI;

public sealed partial class MainWindow : Window
{
    static readonly (string Tag, string Title, string Glyph)[] Pages =
    [
        ("this", "This PC", ""), ("recent", "Recent jobs", ""), ("resources", "Resources", ""),
        ("images", "Images & cache", ""), ("workspaces", "Workspaces", ""), ("general", "General", ""),
    ];

    readonly NavigationView nav = new() { IsSettingsVisible = false, IsBackButtonVisible = NavigationViewBackButtonVisible.Collapsed, IsPaneToggleButtonVisible = false, PaneDisplayMode = NavigationViewPaneDisplayMode.Left, OpenPaneLength = 216 };
    readonly ScrollViewer page = new() { Padding = new Thickness(40, 28, 40, 40) };
    readonly InfoBar said = new() { IsOpen = false, Margin = new Thickness(40, 12, 40, 0) };
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(2) };
    readonly string? shots;
    readonly Tray tray;
    string shown = "this", drawn = "";
    JsonObject view = new();
    bool quitting;
    JobLog? log;
    // The one dialog open, and when it is closed (WinUI stops an app that opens a second). The question before quitting,
    // and the pairing dialog's own way to take a link's address.
    ContentDialog? dialog, leaving;
    Task closed = Task.CompletedTask;
    Func<string, bool>? linked;

    public MainWindow(string? shots)
    {
        this.shots = shots;
        Title = "SuperCI";
        // (The dashboard's flat surfaces, as Windows is set, light or dark: no Mica.)
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "SuperCI.ico"));
        Place();
        // (The first page selected as it is made: a NavigationView told its selection before its items are realized
        // stops the app, "Element not found".)
        foreach (var (tag, title, glyph) in Pages) nav.MenuItems.Add(new NavigationViewItem { Content = title, Tag = tag, Icon = new FontIcon { Glyph = glyph }, IsSelected = tag == shown });
        nav.SelectionChanged += (_, e) => { if (e.SelectedItem is NavigationViewItem i && i.Tag is string t && !(shown == "log" && t == "recent")) Show(t); };
        // (Recent jobs picked again from a log opened in its place: its list.)
        nav.ItemInvoked += (_, e) => { if (shown == "log" && e.InvokedItemContainer?.Tag is "recent") Show("recent"); };
        // (SuperCI's name at the top of the rail, as on the dashboard; Inter for every word.)
        var brand = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 9, Margin = new Thickness(16, 18, 0, 14) };
        brand.Children.Add(new Image { Source = new Microsoft.UI.Xaml.Media.Imaging.BitmapImage(new Uri(Path.Combine(AppContext.BaseDirectory, "Assets", "SuperCI.ico"))), Width = 20, Height = 20 });
        brand.Children.Add(new TextBlock { Text = "SuperCI", FontSize = 15, FontWeight = new Windows.UI.Text.FontWeight { Weight = 650 }, CharacterSpacing = -20, VerticalAlignment = VerticalAlignment.Center });
        nav.PaneHeader = brand;
        nav.FontFamily = Resource<FontFamily>("SuperFont");
        nav.Background = Resource<Brush>("SuperPage");
        var body = new Grid();
        body.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        body.RowDefinitions.Add(new RowDefinition());
        Grid.SetRow(page, 1);
        body.Children.Add(said);
        body.Children.Add(page);
        nav.Content = body;
        Content = nav;
        // Closed: hidden, SuperCI stays in the tray.
        AppWindow.Closing += (_, e) => { if (!quitting) { e.Cancel = true; AppWindow.Hide(); } };
        tray = new Tray(ShowWindow, () => _ = Pause(), () => _ = Quit(), () => DispatcherQueue.TryEnqueue(Exit));
        timer.Tick += async (_, _) => await Refresh();
    }

    /// <summary>Its window, as whoever opens SuperCI expects it: out of the taskbar when it was minimized, on a screen that
    /// is there, and in front.</summary>
    public void ShowWindow()
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } p) p.Restore(true);
        // (The screen it was closed on is there no more.)
        if (DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.None) is null) Place();
        AppWindow.Show();
        Activate();
        Front.Bring(WinRT.Interop.WindowNative.GetWindowHandle(this));
    }

    /// <summary>In the middle of its screen, as large as it should be in that screen's pixels, and never larger than it.</summary>
    void Place()
    {
        var on = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var scale = Front.Scale(WinRT.Interop.WindowNative.GetWindowHandle(this));
        int w = Math.Min((int)(980 * scale), on.Width), h = Math.Min((int)(700 * scale), on.Height);
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(on.X + (on.Width - w) / 2, on.Y + (on.Height - h) / 2, w, h));
    }

    /// <summary>A question, in place of one still open (that one is as if the person closed it).</summary>
    async Task<ContentDialogResult> Ask(ContentDialog d)
    {
        while (dialog is { } open) { open.Hide(); await Task.WhenAny(closed, Task.Delay(300)); }
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        (dialog, closed) = (d, done.Task);
        try
        {
            // (A link that starts SuperCI asks before its window was drawn.)
            while (Content.XamlRoot is null) await Task.Delay(50);
            d.XamlRoot = Content.XamlRoot;
            return await d.ShowAsync();
        }
        finally { dialog = null; done.SetResult(); }
    }

    /// <summary>As the app opens: the host started (or taken on), then drawn every two seconds.</summary>
    public async void Opened()
    {
        Program.Said("opening");
        var a = await Native.CallAsync("opened");
        Program.Said("opened");
        if (a.Text("said") is { Length: > 0 } s) Say(s);
        await Refresh();
        timer.Start();
        if (shots is not null) await Screenshots(shots);
    }

    /// <summary>Another start, or a link: shown, and a join link's pairing opened.</summary>
    public void Reactivated(AppActivationArguments a)
    {
        // (Started again as at sign-in: in the tray already.)
        if (Links.Background(a)) return;
        ShowWindow();
        if (Links.Of(a) is { } link) Open(link);
    }

    public async void Open(string link)
    {
        ShowWindow();
        var said = await Native.CallAsync("link", new JsonObject { ["uri"] = link });
        if (said.Text("page") is { Length: > 0 } to) Show(to);
        if (said.Text("plane") is { Length: > 0 } plane) await Pair(plane);
    }

    void Say(string text, InfoBarSeverity severity = InfoBarSeverity.Warning)
    {
        said.Message = text;
        said.Severity = severity;
        said.IsOpen = text.Length > 0;
    }

    void Show(string tag)
    {
        shown = tag;
        // (What went well on the page before is not this one's.)
        if (said.Severity == InfoBarSeverity.Success) Say("");
        // (Its item selected too, when it was not the one clicked: the page is drawn either way.)
        foreach (var i in nav.MenuItems.OfType<NavigationViewItem>())
        {
            var its = (string)i.Tag == (tag == "log" ? "recent" : tag);
            if (i.IsSelected == its) continue;
            try { i.IsSelected = its; } catch (Exception e) { Program.Said($"page {tag} not selected: {e.Message}"); }
        }
        drawn = "";
        _ = Draw();
    }

    /// <summary>A job's log, in the place of the list it is in.</summary>
    void ShowLog(string title, string sub, string run, string key, string path)
    {
        log = new JobLog(title, sub, run, key, path, () => Show("recent"));
        Show("log");
    }

    async Task Refresh()
    {
        view = await Native.CallAsync("view");
        var count = view.Number("count");
        var state = view.Text("state");
        var joined = view.Text("primary") is "pause" or "resume";
        tray.Update(view.Text("look"), count > 0 ? $"{state} · {count} job{(count == 1 ? "" : "s")}" : state, view.Text("primary") == "resume", joined);
        if (quitting && (await Native.CallAsync("tick")).Flag("quit")) { Exit(); return; }
        await Draw();
    }

    /// <summary>The page shown, drawn again when what it shows changed (the live pages) or when shown again.</summary>
    async Task Draw()
    {
        if (shown == "log" && log is { } l)
        {
            if (!ReferenceEquals(page.Content, l.Root)) { page.Content = l.Root; page.ChangeView(null, 0, null, true); }
            // (A running job's newest lines in sight.)
            if (await l.Look() && l.Running) { page.UpdateLayout(); page.ChangeView(null, page.ScrollableHeight, null, true); }
            return;
        }
        var key = shown switch { "this" or "recent" or "workspaces" => shown + view.ToJsonString(), _ => shown };
        if (key == drawn) return;
        drawn = key;
        // (A page that cannot be drawn says why in its place, and in the app's log: the app goes on.)
        try
        {
            var drew = shown switch
            {
                "this" => DrawThis(),
                "recent" => DrawRecent(),
                "resources" => await DrawResources(),
                "images" => await DrawImages(),
                "workspaces" => DrawWorkspaces(),
                _ => await DrawGeneral(),
            };
            // (Another page was opened while this one asked for what it shows: that one stays.)
            if (drawn == key) page.Content = Wide(drew);
        }
        catch (Exception e)
        {
            Program.Said($"page {key.Split('{')[0]} not drawn: {e}");
            if (drawn == key) page.Content = new TextBlock { Text = $"This page could not be drawn: {e.Message}", TextWrapping = TextWrapping.Wrap };
        }
    }

    // MARK: pieces

    internal static readonly Windows.UI.Text.FontWeight StrongWeight = new() { Weight = 560 }, TitleWeight = new() { Weight = 625 };

    /// <summary>A page's column: as wide as the window lets it, up to a width that reads well, at the left.</summary>
    static Grid Wide(UIElement c)
    {
        var g = new Grid();
        g.ColumnDefinitions.Add(new ColumnDefinition { MaxWidth = 820 });
        g.Children.Add(c);
        return g;
    }
    /// <summary>A page: its title, as the dashboard's, then what it holds.</summary>
    static StackPanel Column(string title, double spacing = 28)
    {
        var c = new StackPanel { Spacing = spacing };
        c.Children.Add(new TextBlock { Text = title, FontSize = 23, FontWeight = TitleWeight, CharacterSpacing = -27, Margin = new Thickness(0, 0, 0, -8) });
        return c;
    }
    static TextBlock Heading(string text) => new() { Text = text, FontSize = 15, FontWeight = TitleWeight, CharacterSpacing = -20 };
    internal static TextBlock Dim(string text) => new() { Text = text, FontSize = 12, TextWrapping = TextWrapping.Wrap, Foreground = Resource<Brush>("SuperFaint") };

    /// <summary>A group: its heading, and rows in a card.</summary>
    static StackPanel Group(string title, IEnumerable<UIElement> rows, string? description = null)
    {
        var g = new StackPanel { Spacing = 8 };
        if (title.Length > 0) g.Children.Add(Heading(title));
        if (description is not null) g.Children.Add(Dim(description));
        // (A soft line between rows, as the dashboard's lists have.)
        var card = new StackPanel();
        foreach (var r in rows)
        {
            if (card.Children.Count > 0) card.Children.Add(new Border { Height = 1, Margin = new Thickness(16, 0, 16, 0), Background = Resource<Brush>("SuperRule") });
            card.Children.Add(r);
        }
        g.Children.Add(new Border { Child = card, CornerRadius = new CornerRadius(12), Background = Resource<Brush>("SuperCard"), BorderBrush = Resource<Brush>("SuperRule"), BorderThickness = new Thickness(1) });
        return g;
    }

    /// <summary>A row: its title, the line under it, and what sits at its end.</summary>
    static Grid Row(string title, string detail, UIElement? end = null, UIElement? start = null)
    {
        var g = new Grid { Padding = new Thickness(16, 11, 16, 11), ColumnSpacing = 12, MinHeight = 52 };
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        g.ColumnDefinitions.Add(new ColumnDefinition());
        g.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        if (start is not null) { Grid.SetColumn((FrameworkElement)start, 0); ((FrameworkElement)start).VerticalAlignment = VerticalAlignment.Center; g.Children.Add(start); }
        var words = new StackPanel { VerticalAlignment = VerticalAlignment.Center };
        words.Children.Add(new TextBlock { Text = title, FontSize = 13, FontWeight = StrongWeight, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });
        if (detail.Length > 0) words.Children.Add(Dim(detail));
        // (From the card's edge where nothing is before them, as its heading is.)
        if (start is null) Grid.SetColumnSpan(words, 2); else Grid.SetColumn(words, 1);
        g.Children.Add(words);
        // (A number, a choice or a switch has no words of its own: a screen reader says the row's.)
        if (end is NumberBox or ComboBox or ToggleSwitch) Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(end, title);
        if (end is not null) { Grid.SetColumn((FrameworkElement)end, 2); ((FrameworkElement)end).VerticalAlignment = VerticalAlignment.Center; g.Children.Add(end); }
        return g;
    }

    internal static Button Action(string text, Func<Task> on, bool accent = false)
    {
        var b = new Button { Content = text, FontSize = 12.5, FontWeight = StrongWeight, Padding = new Thickness(12, 5, 12, 6), CornerRadius = new CornerRadius(8) };
        if (accent) { b.Style = Resource<Style>("AccentButtonStyle"); b.Padding = new Thickness(14, 5, 14, 6); }
        b.Click += async (_, _) => { b.IsEnabled = false; try { await on(); } finally { b.IsEnabled = true; } };
        return b;
    }

    internal static Brush Tone(string tone) => Resource<Brush>(tone switch
    {
        "good" => "SuperGood",
        "warn" => "SuperWarn",
        "bad" => "SuperBad",
        _ => "SuperFaint",
    });

    /// <summary>One of the app's resources (WinUI's theme brushes and styles), as this type. (Compiled ahead of time,
    /// a resource comes back as a WinRT object a plain cast refuses: it is asked for the type instead.)</summary>
    internal static T Resource<T>(string key) where T : class => Application.Current.Resources[key] switch
    {
        T t => t,
        var o => WinRT.CastExtensions.As<T>(o),
    };

    /// <summary>A page of a dashboard's, in the browser (nothing else: its address came from there).</summary>
    static void OpenPage(string url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var u) && (u.Scheme == Uri.UriSchemeHttps || u.Scheme == Uri.UriSchemeHttp)) OpenPath(u.AbsoluteUri);
    }

    /// <summary>What fixes something: a page of this app's, or one of a dashboard's.</summary>
    Button FixButton(JsonNode? f, bool accent = false)
    {
        var (to, url) = (f.Text("page"), f.Text("url"));
        return Action(url.Length > 0 ? $"{f.Text("label")} ↗" : f.Text("label"), () => { if (url.Length > 0) OpenPage(url); else Show(to); return Task.CompletedTask; }, accent);
    }

    internal static void OpenPath(string path)
    {
        try { Process.Start(new ProcessStartInfo(path) { UseShellExecute = true }); } catch (Exception) { /* (Nothing to open it with: nothing happens.) */ }
    }

    // MARK: pages

    UIElement DrawThis()
    {
        var c = Column("This PC");
        var state = new TextBlock { Text = view.Text("state"), FontSize = 13, FontWeight = StrongWeight, Foreground = Tone(view.Text("tone")) };
        var top = new List<UIElement> { Row(view.Text("computer"), view.Text("machine"), state, new FontIcon { Glyph = "", FontSize = 28 }) };
        // (What its jobs start from, while it is being made: how far.)
        if (view["image"] is JsonObject image)
        {
            var far = image["fraction"]?.GetValue<double>();
            top.Add(Row("Getting the image jobs start from", $"{image.Text("words")} · Once, then a job starts in seconds.", new ProgressBar { Width = 160, Maximum = 1, Value = far ?? 0, IsIndeterminate = far is null }));
        }
        c.Children.Add(Group("", top));
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        actions.Children.Add(view.Text("primary") switch
        {
            "pair" => Action("Pair this PC", () => Pair(""), accent: true),
            "start" => Action("Start", Start, accent: true),
            "keep-running" => Action("Keep Running", KeepRunning),
            "resume" => Action("Resume", Pause),
            _ => Action("Pause", Pause),
        });
        actions.Children.Add(Action("Recent jobs", () => { Show("recent"); return Task.CompletedTask; }));
        c.Children.Add(actions);
        if (view["pairing"] is JsonObject p)
        {
            var code = p.Text("code");
            var copy = Action("Copy", () => { var d = new Windows.ApplicationModel.DataTransfer.DataPackage(); d.SetText(code); Windows.ApplicationModel.DataTransfer.Clipboard.SetContent(d); return Task.CompletedTask; });
            c.Children.Add(Group("Pairing", [Row(code, p.Text("hint"), copy)]));
        }
        // (What keeps jobs from coming, and what is up here; then what is only worth knowing.)
        List<UIElement> Issues(bool quiet) => view.Items("issues").Where(i => i.Flag("quiet") == quiet).Select(i =>
        {
            var fixes = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            foreach (var f in i.Items("fixes")) fixes.Children.Add(FixButton(f));
            return (UIElement)Row(i.Text("title"), i.Text("detail"), fixes, new FontIcon { Glyph = quiet ? "" : "", Foreground = Tone(quiet ? "neutral" : "warn") });
        }).ToList();
        if (Issues(false) is { Count: > 0 } loud) c.Children.Add(Group("Needs a look", loud));
        if (Issues(true) is { Count: > 0 } known) c.Children.Add(Group("", known));
        var jobs = view.Items("jobs").Select(j => (UIElement)Row(j.Text("title"), j.Text("detail"), j.Text("steps") is { Length: > 0 } steps ? Action("Log", () => { ShowLog(j.Text("title"), j.Text("detail"), "", "steps", steps); return Task.CompletedTask; }) : null, new ProgressRing { IsActive = true, Width = 16, Height = 16, Foreground = Resource<Brush>("SuperBlue") })).ToList();
        if (jobs.Count == 0) jobs.Add(Row(view.Text("no_jobs"), ""));
        c.Children.Add(Group("Active jobs", jobs));
        var kept = view.Items("allocated").Select(r => (UIElement)Row(r.Text("title"), r.Text("detail"))).ToList();
        if (kept.Count > 0) c.Children.Add(Group("Room for jobs", kept));
        return c;
    }

    UIElement DrawRecent()
    {
        var c = Column("Recent jobs");
        var rows = view.Items("recent").Select(r =>
        {
            var (glyph, tone) = r.Text("outcome") switch { "passed" => ("", "good"), "failed" => ("", "warn"), "cancelled" => ("", "neutral"), _ => ("", "neutral") };
            var ends = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
            if (r.Text("run") is { Length: > 0 } run) ends.Children.Add(Action("Run", () => { OpenPath(run); return Task.CompletedTask; }));
            ends.Children.Add(Action("Log", () => { ShowLog(r.Text("name"), r.Text("detail"), r.Text("run"), "log", r.Text("log")); return Task.CompletedTask; }));
            return (UIElement)Row(r.Text("name"), r.Text("detail"), ends, new FontIcon { Glyph = glyph, Foreground = Tone(tone) });
        }).ToList();
        if (rows.Count == 0) rows.Add(Row("No jobs yet", "Jobs this PC runs are listed here, with their logs."));
        c.Children.Add(Group("", rows));
        return c;
    }

    /// <summary>The settings a button changed, for Resources to be drawn with: not saved yet.</summary>
    JsonObject? draft;

    async Task<UIElement> DrawResources()
    {
        var a = await Native.CallAsync("settings");
        var (s, taken) = (draft ?? a["settings"]!.AsObject(), draft is not null);
        draft = null;
        var m = a["machine"]!;
        Action changed = () => { };
        NumberBox Box(double value, double lo, double hi, Action<int> set)
        {
            var b = new NumberBox { Value = value, Minimum = lo, Maximum = Math.Max(lo, hi), SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Inline, SmallChange = 1, MinWidth = 140 };
            b.ValueChanged += (_, e) => { if (!double.IsNaN(e.NewValue)) { set((int)e.NewValue); changed(); } };
            return b;
        }
        var total = s["total"]!.AsObject();
        var c = Column("Resources");
        c.Children.Add(Group("All jobs together", [
            Row("Cores", "", Box(total.Number("cpus"), 1, m.Number("cpus"), v => total["cpus"] = v)),
            Row("Memory", "GB", Box(total.Number("memory_gb"), 2, m.Number("memory_gb"), v => total["memory_gb"] = v)),
            Row("Job disks", $"GB. {a.Text("job_disks")}", Box(s.Number("total_disk_gb"), 14, 16000, v => s["total_disk_gb"] = v)),
            Row("Jobs at once", "", Box(s.Number("jobs"), 1, 16, v => s["jobs"] = v)),
        ], $"This PC has {m.Number("cpus")} cores and {m.Number("memory_gb")} GB of memory."));
        // (As the numbers above change, before they are saved.)
        TextBlock Count() => new() { FontSize = 13, FontWeight = StrongWeight };
        var (its, others, held) = (Count(), Count(), Dim(""));
        var fits = Group("How many jobs fit at once", [Row("Private GitHub repository", "2 cores · 8 GB of memory", its), Row("Public GitHub repository", "4 cores · 16 GB of memory", others)], a.Text("github_sizes"));
        // (Whose jobs get no room by the numbers above, on a PC that has it.)
        JsonNode? room = null;
        var words = new TextBlock { TextWrapping = TextWrapping.Wrap };
        var make = Action("", async () =>
        {
            var more = await Native.CallAsync("make_room", new JsonObject { ["settings"] = s.DeepClone(), ["public"] = room.Flag("public") });
            if (more["settings"] is not JsonObject with) return;
            (draft, drawn) = (with, "");
            await Draw();
        });
        (make.Content, make.Visibility) = (words, Visibility.Collapsed);
        // (Why some do not fit, then what allows them.)
        fits.Children.Add(held);
        fits.Children.Add(make);
        c.Children.Add(fits);
        c.Children.Add(Group("Limits for each job", [
            Row("Cores", "", Box(s.Number("cpus"), 1, m.Number("cpus"), v => s["cpus"] = v)),
            Row("Memory", "GB", Box(s.Number("memory_gb"), 2, m.Number("memory_gb"), v => s["memory_gb"] = v)),
            Row("Disk", "GB", Box(s.Number("disk_gb"), 14, 1000, v => s["disk_gb"] = v)),
        ]));
        // (What makes room is in sight as the page opens, and Save once it was taken.)
        var save = SaveButton(s);
        void See(UIElement e) => DispatcherQueue.TryEnqueue(Microsoft.UI.Dispatching.DispatcherQueuePriority.Low, () => { page.UpdateLayout(); e.StartBringIntoView(); });
        var asked = 0;
        async void Fits()
        {
            var mine = ++asked;
            var f = await Native.CallAsync("fits", new JsonObject { ["settings"] = s.DeepClone() });
            // (Changed again meanwhile: the later answer is the one.)
            if (mine != asked) return;
            (its.Text, others.Text, held.Text) = (f.Text("private"), f.Text("public"), f.Text("held"));
            held.Visibility = held.Text.Length > 0 ? Visibility.Visible : Visibility.Collapsed;
            (room, words.Text) = (f["make"], f["make"].Text("label"));
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(make, words.Text);
            make.Visibility = room is null ? Visibility.Collapsed : Visibility.Visible;
            if (mine == 1 && taken) See(save);
            else if (mine == 1 && room is not null) See(make);
        }
        changed = Fits;
        Fits();
        c.Children.Add(save);
        return c;
    }

    async Task<UIElement> DrawImages()
    {
        var a = await Native.CallAsync("settings");
        var s = a["settings"]!.AsObject();
        var image = new ComboBox { ItemsSource = new[] { "Full", "Slim" }, SelectedIndex = s.Flag("slim") ? 1 : 0, MinWidth = 160 };
        image.SelectionChanged += (_, _) => s["slim"] = image.SelectedIndex == 1;
        int[] sizes = [0, 10, 25, 50, 100, 250];
        var cache = new ComboBox { ItemsSource = new[] { "Automatic", "10 GB", "25 GB", "50 GB", "100 GB", "250 GB" }, SelectedIndex = Math.Max(0, Array.IndexOf(sizes, s.Number("cache_gb"))), MinWidth = 160 };
        cache.SelectionChanged += (_, _) => s["cache_gb"] = sizes[Math.Max(0, cache.SelectedIndex)];
        var c = Column("Images & cache");
        c.Children.Add(Group("", [
            Row("Image", a.Text("image"), image),
            Row("Caches and artifacts", "The most disk space they can use. Automatic uses up to half the free space and leaves at least 30 GB.", cache),
        ]));
        // (What all of it takes now. The image not chosen any more goes once the other is made.)
        var takes = view.Items("takes").Select(r => (UIElement)Row(r.Text("title"), "", new TextBlock { Text = r.Text("detail"), FontSize = 13, FontWeight = StrongWeight })).ToList();
        if (takes.Count > 0) c.Children.Add(Group("On this disk now", takes, $"{view.Items("allocated").Last().Text("detail")}."));
        c.Children.Add(SaveButton(s));
        return c;
    }

    Button SaveButton(JsonObject s)
    {
        var b = Action("Save", async () =>
        {
            // (What an earlier one said is not this one's.)
            Say("");
            var a = await Native.CallAsync("save", new JsonObject { ["settings"] = s.DeepClone() });
            if (a.Text("error") is { Length: > 0 } e) Say(e);
            else if (!a.Flag("ok")) Say(a.Text("said"));
            else Say("Saved.", InfoBarSeverity.Success);
            drawn = "";
            await Draw();
        }, accent: true);
        b.HorizontalAlignment = HorizontalAlignment.Right;
        return b;
    }

    UIElement DrawWorkspaces()
    {
        var c = Column("Workspaces");
        var cis = view.Items("cis").Select(ci => (UIElement)Row(ci.Text("title"), ci.Text("plane"), new TextBlock { Text = ci.Text("state"), FontSize = 13, FontWeight = StrongWeight, Foreground = Tone(ci.Text("tone")) })).ToList();
        if (cis.Count == 0) cis.Add(Row("Not paired", "Pair this PC with your CI to take its jobs."));
        c.Children.Add(Group("", cis));
        var actions = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        actions.Children.Add(Action(view.Items("cis").Any() ? "Pair with another workspace" : "Pair this PC", () => Pair(""), accent: !view.Items("cis").Any()));
        if (view.Items("cis").Any()) actions.Children.Add(Action(view.Items("cis").Count() > 1 ? "Leave all workspaces…" : "Leave workspace…", Leave));
        c.Children.Add(actions);
        return c;
    }

    async Task<UIElement> DrawGeneral()
    {
        var about = await Native.CallAsync("about");
        var c = Column("General");
        var rows = new List<UIElement> { Row(about.Text("versions"), "SuperCI Host updates itself with your control plane.") };
        if (about.Text("update") is { Length: > 0 } n) rows.Add(Row($"SuperCI {n} is out", "SuperCI Host updates the app between jobs.", Action("Update Now", async () => { await Native.CallAsync("update_now"); Say("SuperCI updates once no job is running.", InfoBarSeverity.Informational); })));
        // (No wider than its switch, so that this is at the row's end, as buttons are.)
        var login = new ToggleSwitch { IsOn = Startup.On, OnContent = "", OffContent = "", MinWidth = 0 };
        login.Toggled += (_, _) => { try { Startup.Set(login.IsOn); } catch (Exception e) { Say(e.Message); } };
        rows.Add(Row("Open at sign-in", "SuperCI runs jobs while it is open.", login));
        var log = about.Text("log");
        rows.Add(Row("Host log", log, Action("Open", () => { OpenPath(log); return Task.CompletedTask; })));
        c.Children.Add(Group("SuperCI", rows));
        c.Children.Add(Action("Quit SuperCI", Quit));
        return c;
    }

    // MARK: what the buttons do

    async Task Start()
    {
        var a = await Native.CallAsync("start");
        if (!a.Flag("ok")) Say(a.Text("said"));
        await Refresh();
    }

    async Task Pause()
    {
        var a = await Native.CallAsync("pause");
        if (a.Text("error") is { Length: > 0 } e) Say(e);
        await Refresh();
    }

    async Task KeepRunning()
    {
        quitting = false;
        await Native.CallAsync("keep_running");
        await Refresh();
    }

    async Task Quit()
    {
        // (Asked already: that question, in front.)
        if (leaving is not null) { ShowWindow(); return; }
        var a = await Native.CallAsync("quit");
        if (a.Flag("quit")) { Exit(); return; }
        if (a["ask"] is not JsonObject ask) return;
        ShowWindow();
        var buttons = ask["buttons"]!.AsArray().Select(b => b!.GetValue<string>()).ToArray();
        var d = leaving = new ContentDialog { Title = ask.Text("title"), Content = new TextBlock { Text = ask.Text("detail"), TextWrapping = TextWrapping.Wrap }, PrimaryButtonText = buttons[0], SecondaryButtonText = buttons[1], CloseButtonText = buttons[2], DefaultButton = ContentDialogButton.Primary };
        var r = await Ask(d);
        leaving = null;
        if (r == ContentDialogResult.Primary) { await Native.CallAsync("wait_to_quit"); quitting = true; await Refresh(); }
        else if (r == ContentDialogResult.Secondary) { await Native.CallAsync("stop_and_quit"); Exit(); }
    }

    void Exit()
    {
        quitting = true;
        timer.Stop();
        tray.Dispose();
        Close();
        Application.Current.Exit();
    }

    async Task Leave()
    {
        var many = view.Items("cis").Count() > 1;
        var d = new ContentDialog { Title = many ? "Leave every workspace?" : "Leave this workspace?", Content = "Its jobs stop and this PC's key, images and caches are removed.", PrimaryButtonText = "Leave", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close };
        if (await Ask(d) != ContentDialogResult.Primary) return;
        var a = await Native.CallAsync("leave");
        Say(a.Flag("ok") ? "This PC left. Its images and caches were removed." : a.Text("said"), a.Flag("ok") ? InfoBarSeverity.Success : InfoBarSeverity.Warning);
        await Refresh();
    }

    /// <summary>Pairing: the control plane's address (a superci://join link fills it) and this PC's name; then the code
    /// to approve, until it is approved, refused, cancelled or expires.</summary>
    async Task Pair(string plane)
    {
        // (Open already: the link's address goes in it.)
        if (linked is { } take && take(plane)) return;
        var address = new TextBox { Header = "Control plane address", Text = plane, PlaceholderText = "https://…" };
        var name = new TextBox { Header = "Computer name", Text = Environment.MachineName };
        var why = new TextBlock { TextWrapping = TextWrapping.Wrap, Foreground = Tone("warn") };
        var form = new StackPanel { Spacing = 12, MinWidth = 380 };
        form.Children.Add(Dim("Paste the address from your dashboard: Providers, Your computers, Add a computer. On SuperCI Cloud, the address of any page of your workspace works."));
        form.Children.Add(address);
        var cloud = new HyperlinkButton { Content = "Open SuperCI Cloud ↗", NavigateUri = new Uri("https://superci.dev/cloud"), Padding = new Thickness(0) };
        form.Children.Add(cloud);
        form.Children.Add(name);
        form.Children.Add(why);
        const string title = "Pair this PC";
        var d = new ContentDialog { Title = title, Content = form, PrimaryButtonText = "Get pairing code", CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Primary };
        void Check()
        {
            d.IsPrimaryButtonEnabled = IsAddress(address.Text.Trim());
            cloud.Visibility = d.IsPrimaryButtonEnabled ? Visibility.Collapsed : Visibility.Visible;
        }
        address.TextChanged += (_, _) => Check();
        Check();
        var waiting = false;
        d.PrimaryButtonClick += async (_, e) =>
        {
            if (waiting) { e.Cancel = true; return; }
            e.Cancel = true;
            var deferral = e.GetDeferral();
            var a = await Native.CallAsync("pair", new JsonObject { ["plane"] = address.Text.Trim(), ["name"] = name.Text.Trim() });
            deferral.Complete();
            if (!a.Flag("ok")) { why.Text = a.Text("said"); return; }
            waiting = true;
            // (Not let in: what was typed again, with why, to try once more.)
            Waiting(d, said =>
            {
                waiting = false;
                (d.Title, d.Content, why.Text) = (title, form, said);
                Check();
            });
        };
        // (Not once it waits for a code's approval, unless it is the same one: then a new dialog, in its place.)
        Func<string, bool> fill = p => { if (p.Length == 0) return true; if (waiting) return p == address.Text.Trim(); address.Text = p; return true; };
        linked = fill;
        await Ask(d);
        if (linked == fill) linked = null;
        await Native.CallAsync("cancel_pair");
        await Refresh();
    }

    /// <summary>Whether a control plane can be asked for at what was typed (as the shared model's is_address has it).</summary>
    static bool IsAddress(string t) =>
        !t.Any(char.IsWhiteSpace) && Uri.TryCreate(t.Contains("://") ? t : "https://" + t, UriKind.Absolute, out var u) &&
        (u.IsLoopback || (u.Scheme == "https" && (t.Contains("://") || u.Host.Contains('.'))));

    /// <summary>The code to approve and the time it has left, until the join ends: then served, or `back` with why not.</summary>
    void Waiting(ContentDialog d, Action<string> back)
    {
        var code = new TextBlock { Text = "…", FontSize = 32, FontFamily = new FontFamily("Cascadia Mono, Consolas"), HorizontalAlignment = HorizontalAlignment.Center, IsTextSelectionEnabled = true };
        var left = new TextBlock { Text = "Waiting for approval", HorizontalAlignment = HorizontalAlignment.Center, Foreground = Tone("neutral") };
        var body = new StackPanel { Spacing = 12, MinWidth = 380 };
        body.Children.Add(Dim("Providers → Your computers, or superci hosts approve."));
        body.Children.Add(code);
        body.Children.Add(left);
        d.Title = "Approve on your dashboard";
        d.Content = body;
        d.IsPrimaryButtonEnabled = false;
        var t = new DispatcherTimer { Interval = TimeSpan.FromSeconds(1) };
        t.Tick += async (_, _) =>
        {
            var p = await Native.CallAsync("pairing");
            // (One asked before the last answer came: it is over.)
            if (!t.IsEnabled) return;
            switch (p.Text("state"))
            {
                case "waiting":
                    code.Text = p.Text("code");
                    var s = p.Number("left_s");
                    left.Text = $"Waiting for approval · expires in {s / 60}:{s % 60:00}";
                    break;
                case "paired" when p.Flag("asking"): (code.Visibility, left.Text) = (Visibility.Collapsed, "Paired. Asking what is left to do…"); break;
                case "paired": t.Stop(); Paired(d, p); break;
                default: t.Stop(); back(p.Text("said") is { Length: > 0 } w ? w : "Not paired."); break;
            }
        };
        d.Closed += (_, _) => t.Stop();
        t.Start();
    }

    /// <summary>Paired: the one thing left until its jobs come here, with the page where it is done; or that nothing is.</summary>
    void Paired(ContentDialog d, JsonNode p)
    {
        var (ci, left) = (p.Text("title"), p["left"]);
        d.Title = ci.Length > 0 ? $"This PC is in {ci}" : "This PC is paired";
        var body = new StackPanel { Spacing = 12, MinWidth = 380 };
        if (left is not null)
        {
            body.Children.Add(Dim("One thing is left to set up."));
            body.Children.Add(new TextBlock { Text = left.Text("title"), FontSize = 15, FontWeight = StrongWeight, TextWrapping = TextWrapping.Wrap });
            body.Children.Add(new TextBlock { Text = left.Text("detail"), TextWrapping = TextWrapping.Wrap });
            foreach (var f in left.Items("fixes"))
            {
                var fix = FixButton(f, accent: true);
                // (A page of this window's, behind the dialog.)
                if (f.Text("page").Length > 0) fix.Click += (_, _) => d.Hide();
                body.Children.Add(fix);
            }
        }
        else body.Children.Add(new TextBlock { Text = p.Flag("making") ? "Its jobs can run here once the image they start from is made. That happens once, by itself, and takes a while." : "Its jobs can run here now.", TextWrapping = TextWrapping.Wrap });
        d.Content = body;
        d.PrimaryButtonText = "";
        d.CloseButtonText = left is null ? "Done" : "Later";
        d.DefaultButton = ContentDialogButton.Close;
        _ = Refresh();
    }

    // MARK: screenshots

    /// <summary>`--screenshots=DIR`: each page drawn and kept as a PNG there, then the app quits (its CI's look at it).</summary>
    async Task Screenshots(string dir)
    {
        Directory.CreateDirectory(dir);
        // (Then a job's log: the latest that failed.)
        var failed = view.Items("recent").FirstOrDefault(r => r.Text("outcome") == "failed");
        foreach (var tag in Pages.Select(p => p.Tag).Concat(failed is null ? [] : ["log"]))
        {
            if (tag == "log") ShowLog(failed.Text("name"), failed.Text("detail"), failed.Text("run"), "log", failed.Text("log")); else Show(tag);
            await Task.Delay(1500);
            Program.Said($"picture of {tag}");
            var r = new Microsoft.UI.Xaml.Media.Imaging.RenderTargetBitmap();
            await r.RenderAsync(nav);
            var pixels = await r.GetPixelsAsync();
            using var file = File.Create(Path.Combine(dir, $"{tag}.png"));
            using var stream = file.AsRandomAccessStream();
            var e = await Windows.Graphics.Imaging.BitmapEncoder.CreateAsync(Windows.Graphics.Imaging.BitmapEncoder.PngEncoderId, stream);
            e.SetPixelData(Windows.Graphics.Imaging.BitmapPixelFormat.Bgra8, Windows.Graphics.Imaging.BitmapAlphaMode.Premultiplied, (uint)r.PixelWidth, (uint)r.PixelHeight, 96, 96, System.Runtime.InteropServices.WindowsRuntime.WindowsRuntimeBufferExtensions.ToArray(pixels));
            await e.FlushAsync();
        }
        Exit();
    }
}

/// <summary>Opening at sign-in: the person's Run key, opening it in the tray.</summary>
static class Startup
{
    const string Key = @"Software\Microsoft\Windows\CurrentVersion\Run";
    public static bool On => Microsoft.Win32.Registry.CurrentUser.OpenSubKey(Key)?.GetValue("SuperCI") is string;
    public static void Set(bool on)
    {
        using var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(Key);
        if (on) k.SetValue("SuperCI", $"\"{Environment.ProcessPath}\" --background");
        else k.DeleteValue("SuperCI", throwOnMissingValue: false);
    }
}
