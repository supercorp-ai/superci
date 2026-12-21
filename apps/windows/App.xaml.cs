// SuperCI for Windows: one app at a time (a second start, or a superci:// link, goes to the one running), opened in
// the tray at sign-in (`--background`), its window shown otherwise. The host follows the app: started as it opens,
// stopped as it quits (after its jobs, when asked so).
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;

namespace SuperCI;

public static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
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
    }

    protected override void OnLaunched(LaunchActivatedEventArgs e)
    {
        Links.Register();
        var shots = args.FirstOrDefault(a => a.StartsWith("--screenshots=", StringComparison.Ordinal))?["--screenshots=".Length..];
        window = new MainWindow(shots);
        AppInstance.GetCurrent().Activated += (_, a) => window.DispatcherQueue.TryEnqueue(() => window.Reactivated(a));
        var first = AppInstance.GetCurrent().GetActivatedEventArgs();
        var link = Links.Of(first) ?? args.FirstOrDefault(a => a.StartsWith("superci:", StringComparison.OrdinalIgnoreCase));
        if (link is not null) window.Open(link);
        else if (shots is not null || !args.Contains("--background")) window.ShowWindow();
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
