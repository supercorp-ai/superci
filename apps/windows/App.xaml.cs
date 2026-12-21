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
        var me = AppInstance.FindOrRegisterForKey("SuperCI");
        if (!me.IsCurrent)
        {
            // (Redirected from another thread: this one's must not wait on itself.)
            var activated = AppInstance.GetCurrent().GetActivatedEventArgs();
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
        var link = Links.Of(first) ?? args.FirstOrDefault(a => a.StartsWith("superci:", StringComparison.OrdinalIgnoreCase));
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

    public static string? Of(AppActivationArguments a) => a.Kind switch
    {
        ExtendedActivationKind.Protocol => (a.Data as Windows.ApplicationModel.Activation.IProtocolActivatedEventArgs)?.Uri.AbsoluteUri,
        ExtendedActivationKind.Launch => (a.Data as Windows.ApplicationModel.Activation.ILaunchActivatedEventArgs)?.Arguments.Split(' ').FirstOrDefault(w => w.Trim('"').StartsWith("superci:", StringComparison.OrdinalIgnoreCase))?.Trim('"'),
        _ => null,
    };
}
