// A job's log in the window, as the dashboard's job page: its steps, each with how it went, its time and its lines, to
// open, search and copy; read again as they are written while the job runs (the native library's `log` and `log_lines`).
using System.Text.Json.Nodes;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;

namespace SuperCI;

sealed class JobLog
{
    /// <summary>The page: its way back, the job, what to find, then its steps.</summary>
    public StackPanel Root { get; } = new() { Spacing = 14, HorizontalAlignment = HorizontalAlignment.Stretch };
    /// <summary>Whether its job runs still (read from its folder, not from an ended job's log).</summary>
    public bool Running => key == "steps";

    readonly string key, path;
    readonly StackPanel steps = new() { Spacing = 5 };
    readonly TextBox find = new() { PlaceholderText = "Find in the log", FontSize = 13 };
    readonly HashSet<int> open = [], touched = [];
    JsonObject told = new();
    string drawn = "";
    bool drawing;

    public JobLog(string title, string sub, string run, string key, string path, Action back)
    {
        (this.key, this.path) = (key, path);
        var to = new HyperlinkButton { Content = "‹ Recent jobs", FontSize = 12.5, Padding = new Thickness(0), Foreground = MainWindow.Resource<Brush>("SuperFaint") };
        to.Click += (_, _) => back();
        Root.Children.Add(to);

        var head = new Grid { ColumnSpacing = 12 };
        head.ColumnDefinitions.Add(new ColumnDefinition());
        head.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var words = new StackPanel { Spacing = 2 };
        words.Children.Add(new TextBlock { Text = title, FontSize = 20, FontWeight = MainWindow.StrongWeight, CharacterSpacing = -20, TextTrimming = TextTrimming.CharacterEllipsis });
        words.Children.Add(MainWindow.Dim(sub));
        head.Children.Add(words);
        var ends = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8, VerticalAlignment = VerticalAlignment.Center };
        if (run.Length > 0) ends.Children.Add(MainWindow.Action("GitHub", () => { MainWindow.OpenPath(run); return Task.CompletedTask; }));
        ends.Children.Add(MainWindow.Action("Copy", Copy));
        Grid.SetColumn(ends, 1);
        head.Children.Add(ends);
        Root.Children.Add(head);

        find.TextChanged += async (_, _) => await Draw();
        Root.Children.Add(find);
        Root.Children.Add(steps);
    }

    Task<JsonObject> Ask(string op, params (string, JsonNode)[] with)
    {
        var o = new JsonObject { [key] = path };
        foreach (var (k, v) in with) o[k] = v;
        return Native.CallAsync(op, o);
    }

    /// <summary>Its steps now, drawn when they changed (said back). A failed step and the one running are open.</summary>
    public async Task<bool> Look()
    {
        if (drawn.Length > 0 && !Running) return false;
        var now = await Ask("log");
        var text = now.ToJsonString();
        if (text == drawn) return false;
        (told, drawn) = (now, text);
        var all = told.Items("steps").ToList();
        for (var i = 0; i < all.Count; i++)
        {
            if (touched.Contains(i)) continue;
            if (all.Count == 1 || all[i].Text("state") is "failure" or "running") open.Add(i); else open.Remove(i);
        }
        await Draw();
        return true;
    }

    async Task Draw()
    {
        // (One at a time; what was asked meanwhile is drawn after.)
        if (drawing) return;
        drawing = true;
        try
        {
            string what;
            do
            {
                what = find.Text + drawn + string.Join(',', open);
                var looked = find.Text.Trim();
                var rows = new List<UIElement>();
                var i = 0;
                foreach (var s in told.Items("steps").ToList())
                {
                    var at = i++;
                    var has = s.Number("size") > 0;
                    var shown = has && (looked.Length > 0 || open.Contains(at));
                    var lines = shown ? await Ask("log_lines", ("step", at), ("find", looked)) : null;
                    if (looked.Length > 0 && !lines.Items("lines").Any()) continue;
                    rows.Add(Head(s, at, has, shown));
                    if (lines is not null) rows.Add(Lines(lines));
                }
                if (rows.Count == 0) rows.Add(MainWindow.Dim(looked.Length > 0 ? "No lines match" : Running ? "Starting. Its steps show here as they run." : "Nothing was kept of this job."));
                steps.Children.Clear();
                foreach (var r in rows) steps.Children.Add(r);
            } while (what != find.Text + drawn + string.Join(',', open));
        }
        finally { drawing = false; }
    }

    /// <summary>A step: its arrow, how it went, its name and its time; pressed, its lines open or close.</summary>
    Button Head(JsonNode s, int at, bool has, bool shown)
    {
        var state = s.Text("state");
        var g = new Grid { ColumnSpacing = 10 };
        for (var c = 0; c < 4; c++) g.ColumnDefinitions.Add(new ColumnDefinition { Width = c == 2 ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
        void Put(FrameworkElement e, int c) { e.VerticalAlignment = VerticalAlignment.Center; Grid.SetColumn(e, c); g.Children.Add(e); }
        Put(new FontIcon { Glyph = shown ? "\uE70D" : "\uE76C", FontSize = 10, Width = 12, Opacity = has ? 1 : 0, Foreground = MainWindow.Tone("") }, 0);
        if (state == "running") Put(new ProgressRing { IsActive = true, Width = 14, Height = 14, MinWidth = 14, MinHeight = 14, Foreground = MainWindow.Resource<Brush>("SuperBlue") }, 1);
        else
        {
            var (glyph, tone) = state switch { "success" => ("\uEC61", "good"), "failure" => ("\uEB90", "bad"), "console" => ("\uE756", ""), _ => ("\uECC9", "") };
            Put(new FontIcon { Glyph = glyph, FontSize = 14, Foreground = MainWindow.Tone(tone) }, 1);
        }
        var name = new TextBlock { Text = s.Text("name"), FontSize = 13, FontWeight = MainWindow.StrongWeight, TextTrimming = TextTrimming.CharacterEllipsis };
        if (state == "skipped") name.Foreground = MainWindow.Tone("");
        Put(name, 2);
        Put(MainWindow.Dim(state == "skipped" ? "Skipped" : s.Text("time")), 3);
        var b = new Button { Content = g, HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new Thickness(12, 7, 12, 7), CornerRadius = new CornerRadius(8), Background = MainWindow.Resource<Brush>("SuperCard"), BorderThickness = new Thickness(0) };
        b.Click += async (_, _) =>
        {
            if (!has) return;
            touched.Add(at);
            if (!open.Remove(at)) open.Add(at);
            await Draw();
        };
        return b;
    }

    /// <summary>A step's lines as text to select: their numbers, the terminal's colours, errors and warnings in theirs.</summary>
    static RichTextBlock Lines(JsonObject got)
    {
        var t = new RichTextBlock { FontFamily = new FontFamily("Cascadia Mono, Consolas"), FontSize = 12, LineHeight = 18, IsTextSelectionEnabled = true, Margin = new Thickness(12, 2, 8, 8) };
        void Line(params Run[] runs) { var p = new Paragraph(); foreach (var r in runs) p.Inlines.Add(r); t.Blocks.Add(p); }
        var faint = MainWindow.Tone("");
        if (got.Number("left") is > 0 and var left) Line(new Run { Text = $"{left:N0} earlier lines are in the file", Foreground = faint });
        foreach (var l in got.Items("lines"))
        {
            var kind = l.Text("kind");
            var runs = new List<Run> { new() { Text = $"{l.Number("n"),5}  ", Foreground = faint } };
            foreach (var p in l.Items("text"))
            {
                var r = new Run { Text = p.Text("text") };
                if (p.Flag("bold") || kind == "group") r.FontWeight = FontWeights.SemiBold;
                if (Colour(p.Text("color") is { Length: > 0 } c ? c : kind) is { } brush) r.Foreground = brush;
                runs.Add(r);
            }
            Line([.. runs]);
        }
        return t;
    }

    /// <summary>The terminal's colours, readable on the page in light and in dark; none is the page's own ink.</summary>
    static Brush? Colour(string name)
    {
        var dark = Application.Current.RequestedTheme == ApplicationTheme.Dark;
        uint? c = name switch
        {
            "red" or "error" => dark ? 0xF87171u : 0xC93A3Au,
            "green" => dark ? 0x4ADE80u : 0x1E8A42u,
            "yellow" or "warning" => dark ? 0xE5B454u : 0x9A6700u,
            "blue" or "command" => dark ? 0x6EA8FFu : 0x2563EBu,
            "magenta" => dark ? 0xC79BFFu : 0x9333EAu,
            "cyan" => dark ? 0x5CCFE6u : 0x0E7490u,
            "black" => dark ? 0x7C7D84u : 0x8A8A90u,
            _ => null,
        };
        return c is { } v ? new SolidColorBrush(Windows.UI.Color.FromArgb(255, (byte)(v >> 16), (byte)(v >> 8), (byte)v)) : null;
    }

    /// <summary>The whole log, copied (without what the machine said, unless that is all there is).</summary>
    async Task Copy()
    {
        var all = told.Items("steps").ToList();
        var text = new System.Text.StringBuilder();
        for (var i = 0; i < all.Count; i++)
        {
            if (all[i].Text("state") == "console" && all.Count > 1) continue;
            foreach (var l in (await Ask("log_lines", ("step", i), ("most", 10_000_000))).Items("lines")) text.AppendLine(string.Concat(l.Items("text").Select(p => p.Text("text"))));
        }
        var d = new Windows.ApplicationModel.DataTransfer.DataPackage();
        d.SetText(text.ToString());
        Windows.ApplicationModel.DataTransfer.Clipboard.SetContent(d);
    }
}
