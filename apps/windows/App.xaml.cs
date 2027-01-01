// SuperCI for Windows: one app at a time (a second start, or a superci:// link, goes to the one running), opened in
// the tray at sign-in (`--background`), its window shown otherwise. The host follows the app: started as it opens,
// stopped as it quits (after its jobs, when asked so).
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace SuperCI;

public static class Program
{
    /// <summary>Where the app says what stopped it: %LOCALAPPDATA%\SuperCI\app.log.</summary>
    public static readonly string Log = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "SuperCI", "app.log");

    public static void Said(string what)
    {
        try { Directory.CreateDirectory(Path.GetDirectoryName(Log)!); File.AppendAllText(Log, $"{DateTime.UtcNow:u} {what}{Environment.NewLine}"); }
        catch (Exception) { /* (Nowhere to say it.) */ }
    }

    [STAThread]
    static int Main(string[] args)
    {
        AppDomain.CurrentDomain.UnhandledException += (_, e) => Said($"stopped: {e.ExceptionObject}");
        TaskScheduler.UnobservedTaskException += (_, e) => { Said($"a task failed: {e.Exception}"); e.SetObserved(); };
        WinRT.ComWrappersSupport.InitializeComWrappers();
        // (Its uninstaller's, once it is closed: see installer.iss.)
        if (args.Contains("--forget")) { Links.Forget(); Startup.Set(false); return 0; }
        var me = AppInstance.FindOrRegisterForKey("SuperCI");
        if (!me.IsCurrent)
        {
            // (Redirected from another thread: this one's must not wait on itself.)
            var activated = AppInstance.GetCurrent().GetActivatedEventArgs();
            // (The person opened this one: it may be in front, and hands that on to the one running.)
            Front.Allow(me.ProcessId);
            Task.Run(() => me.RedirectActivationToAsync(activated).AsTask().Wait()).Wait();
            return 0;
        }
        Application.Start(p =>
        {
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            _ = new App(args);
        });
        return 0;
    }
}

public partial class App : Application
{
    readonly string[] args;
    MainWindow? window;

    public App(string[] args)
    {
        this.args = args;
        InitializeComponent();
        UnhandledException += (_, e) => Program.Said($"stopped: {e.Exception}");
        DebugSettings.XamlResourceReferenceFailed += (_, e) => Program.Said($"a resource not found: {e.Message}");
    }

    protected override void OnLaunched(LaunchActivatedEventArgs e)
    {
        Links.Register();
        var shots = args.FirstOrDefault(a => a.StartsWith("--screenshots=", StringComparison.Ordinal))?["--screenshots=".Length..];
        Program.Said($"started {string.Join(' ', args)}");
        window = new MainWindow(shots);
        Program.Said("its window made");
        AppInstance.GetCurrent().Activated += (_, a) => window.DispatcherQueue.TryEnqueue(() => window.Reactivated(a));
        var first = AppInstance.GetCurrent().GetActivatedEventArgs();
        var link = Links.Of(first) ?? Links.In(args);
        if (link is not null) window.Open(link);
        else if (shots is not null || !args.Contains("--background")) window.ShowWindow();
        Program.Said("shown");
        window.Opened();
    }
}

/// <summary>superci:// links: registered for this user (the app is unpackaged), and read from an activation.</summary>
static class Links
{
    public static void Register()
    {
        try { ActivationRegistrationManager.RegisterForProtocolActivation("superci", $"{Environment.ProcessPath},0", "SuperCI", Environment.ProcessPath); }
        catch (Exception) { /* (Links then open nothing; the app works the same.) */ }
    }

    /// <summary>No longer this app's: Windows goes on offering a link to every app that asked for it, one that is gone too, and
    /// with another copy of SuperCI there it asks which to open.</summary>
    public static void Forget()
    {
        try { ActivationRegistrationManager.UnregisterForProtocolActivation("superci", Environment.ProcessPath); }
        catch (Exception) { /* (Never registered.) */ }
    }

    /// <summary>Started as at sign-in (see `Startup`): nothing to show.</summary>
    public static bool Background(AppActivationArguments a) => a.Kind == ExtendedActivationKind.Launch && (a.Data as Windows.ApplicationModel.Activation.ILaunchActivatedEventArgs)?.Arguments.Contains("--background", StringComparison.Ordinal) == true;

    /// <summary>The link in a command line's words (Windows starts the app with `----ms-protocol:superci://…`).</summary>
    public static string? In(IEnumerable<string> words) => words.Select(w => w.IndexOf("superci:", StringComparison.OrdinalIgnoreCase) is >= 0 and var i ? w[i..].Trim('"') : null).FirstOrDefault(l => l is not null);

    public static string? Of(AppActivationArguments a) => a.Kind switch
    {
        ExtendedActivationKind.Protocol => (a.Data as Windows.ApplicationModel.Activation.IProtocolActivatedEventArgs)?.Uri.AbsoluteUri,
        ExtendedActivationKind.Launch => (a.Data as Windows.ApplicationModel.Activation.ILaunchActivatedEventArgs) is { } l ? In(l.Arguments.Split(' ')) : null,
        _ => null,
    };
}
