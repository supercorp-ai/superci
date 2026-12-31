// The tray icon: where this PC stands (its look, said on hover), and a menu to open SuperCI, pause or resume, and quit.
// Windows' own notification area (Shell_NotifyIcon), through a hidden window of the app's thread.
using System.Runtime.InteropServices;

namespace SuperCI;

sealed unsafe partial class Tray : IDisposable
{
    const uint WM_APP_TRAY = 0x8000 + 1, WM_NULL = 0, WM_CLOSE = 0x0010, WM_COMMAND = 0x0111, WM_LBUTTONUP = 0x0202, WM_RBUTTONUP = 0x0205, WM_CONTEXTMENU = 0x007B;
    // (Version 4: the icon chosen, with the mouse, or from the keyboard and by a screen reader.)
    const uint NIN_SELECT = 0x0400, NIN_KEYSELECT = 0x0401;
    const uint WS_POPUP = 0x80000000, WS_EX_TOOLWINDOW = 0x80;
    const uint NIM_ADD = 0, NIM_MODIFY = 1, NIM_DELETE = 2, NIM_SETVERSION = 4;
    const uint NIF_MESSAGE = 1, NIF_ICON = 2, NIF_TIP = 4, NIF_SHOWTIP = 0x80;
    const uint MF_STRING = 0, MF_GRAYED = 1, MF_SEPARATOR = 0x800;
    const uint TPM_RIGHTBUTTON = 2, TPM_RETURNCMD = 0x100;
    const uint IMAGE_ICON = 1, LR_LOADFROMFILE = 0x10, LR_DEFAULTSIZE = 0x40;
    const int OPEN = 1, PAUSE = 2, QUIT = 3;

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct NOTIFYICONDATAW
    {
        public uint cbSize; public nint hWnd; public uint uID; public uint uFlags; public uint uCallbackMessage; public nint hIcon;
        public fixed char szTip[128];
        public uint dwState, dwStateMask;
        public fixed char szInfo[256];
        public uint uVersion;
        public fixed char szInfoTitle[64];
        public uint dwInfoFlags; public Guid guidItem; public nint hBalloonIcon;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct WNDCLASSEXW
    {
        public uint cbSize, style; public delegate* unmanaged<nint, uint, nint, nint, nint> lpfnWndProc; public int cbClsExtra, cbWndExtra;
        public nint hInstance, hIcon, hCursor, hbrBackground; public char* lpszMenuName, lpszClassName; public nint hIconSm;
    }

    [StructLayout(LayoutKind.Sequential)] struct POINT { public int x, y; }

    [LibraryImport("shell32.dll")] private static partial int Shell_NotifyIconW(uint message, NOTIFYICONDATAW* data);
    [LibraryImport("user32.dll")] private static partial ushort RegisterClassExW(WNDCLASSEXW* c);
    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial nint CreateWindowExW(uint ex, string cls, string name, uint style, int x, int y, int w, int h, nint parent, nint menu, nint inst, nint param);
    [LibraryImport("user32.dll")] private static partial nint DefWindowProcW(nint h, uint m, nint w, nint l);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool DestroyWindow(nint h);
    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial nint LoadImageW(nint inst, string name, uint type, int cx, int cy, uint flags);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool DestroyIcon(nint icon);
    [LibraryImport("user32.dll")] private static partial nint CreatePopupMenu();
    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool AppendMenuW(nint menu, uint flags, nint id, string? text);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool DestroyMenu(nint menu);
    [LibraryImport("user32.dll")] private static partial int TrackPopupMenuEx(nint menu, uint flags, int x, int y, nint hwnd, nint tpm);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool GetCursorPos(POINT* p);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool SetForegroundWindow(nint h);
    [LibraryImport("user32.dll")] [return: MarshalAs(UnmanagedType.Bool)] private static partial bool PostMessageW(nint h, uint m, nint w, nint l);
    [LibraryImport("user32.dll", StringMarshalling = StringMarshalling.Utf16)] private static partial uint RegisterWindowMessageW(string name);
    [LibraryImport("kernel32.dll")] private static partial nint GetModuleHandleW(nint name);

    static Tray? current;
    static readonly uint TaskbarCreated = RegisterWindowMessageW("TaskbarCreated");

    readonly nint window;
    readonly Action open, pause, quit, close;
    nint icon;
    string look = "out", said = "SuperCI";
    // (`shown`: the taskbar has it. `four`: it tells of the icon as version 4 does.)
    bool paused, canPause, shown, four, menu;

    public Tray(Action open, Action pause, Action quit, Action close)
    {
        (this.open, this.pause, this.quit, this.close) = (open, pause, quit, close);
        current = this;
        fixed (char* name = "SuperCI.Tray")
        {
            var c = new WNDCLASSEXW { cbSize = (uint)sizeof(WNDCLASSEXW), lpfnWndProc = &Proc, hInstance = GetModuleHandleW(0), lpszClassName = name };
            RegisterClassExW(&c);
        }
        // (Never shown, in no list of windows. Not a message-only one: those are told nothing that is said to every window,
        // Explorer's "the taskbar is there again" among it, and cannot come to the front for the menu to close.)
        window = CreateWindowExW(WS_EX_TOOLWINDOW, "SuperCI.Tray", "SuperCI", WS_POPUP, 0, 0, 0, 0, 0, 0, GetModuleHandleW(0), 0);
        Show();
    }

    /// <summary>Its look (`dev.superci.SuperCI-<look>` as SuperCI for Linux names it) and what it says on hover.</summary>
    public void Update(string look, string said, bool paused, bool canPause)
    {
        var changed = look != this.look || said != this.said;
        (this.look, this.said, this.paused, this.canPause) = (look, said, paused, canPause);
        // (Not there yet: opened at sign-in before the taskbar was, say. Asked for again until it is.)
        if (changed || !shown) Show();
    }

    /// <summary>Its icon for the taskbar's colours: light on a dark taskbar, dark on a light one.</summary>
    static string IconFile(string look)
    {
        var light = Microsoft.Win32.Registry.GetValue(@"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "SystemUsesLightTheme", 0) is int v && v == 1;
        return Path.Combine(AppContext.BaseDirectory, "Assets", $"{look}-{(light ? "dark" : "light")}.ico");
    }

    void Show()
    {
        var old = icon;
        icon = LoadImageW(0, IconFile(look), IMAGE_ICON, 0, 0, LR_LOADFROMFILE | LR_DEFAULTSIZE);
        var d = new NOTIFYICONDATAW { cbSize = (uint)sizeof(NOTIFYICONDATAW), hWnd = window, uID = 1, uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP, uCallbackMessage = WM_APP_TRAY, hIcon = icon, uVersion = 4 };
        var tip = said.Length > 127 ? said[..127] : said;
        for (var i = 0; i < tip.Length; i++) d.szTip[i] = tip[i];
        if (!shown || Shell_NotifyIconW(NIM_MODIFY, &d) == 0)
        {
            shown = Shell_NotifyIconW(NIM_ADD, &d) != 0;
            four = Shell_NotifyIconW(NIM_SETVERSION, &d) != 0;
        }
        if (old != 0) DestroyIcon(old);
    }

    /// <summary>Its menu, where the icon was pressed (from the keyboard: at the icon).</summary>
    void Menu(POINT p)
    {
        if (menu) return;
        menu = true;
        var m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING | MF_GRAYED, 0, said);
        AppendMenuW(m, MF_SEPARATOR, 0, null);
        AppendMenuW(m, MF_STRING, OPEN, "Open SuperCI");
        if (canPause) AppendMenuW(m, MF_STRING, PAUSE, paused ? "Resume" : "Pause");
        AppendMenuW(m, MF_SEPARATOR, 0, null);
        AppendMenuW(m, MF_STRING, QUIT, "Quit SuperCI");
        // (In front, so the menu closes when clicked away from; then a message to itself, or the next one closes at once.)
        SetForegroundWindow(window);
        var chosen = TrackPopupMenuEx(m, TPM_RIGHTBUTTON | TPM_RETURNCMD, p.x, p.y, window, 0);
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(m);
        menu = false;
        switch (chosen) { case OPEN: open(); break; case PAUSE: pause(); break; case QUIT: quit(); break; }
    }

    [UnmanagedCallersOnly]
    static nint Proc(nint h, uint m, nint w, nint l)
    {
        var t = current;
        if (t is not null && m == WM_APP_TRAY)
        {
            // (Version 4: the event in the low word, and where in the other parameter. It tells of a press twice, as the
            // button's and as what it means: the second is taken. An older taskbar tells of the button only.)
            POINT p;
            switch ((uint)(l & 0xFFFF))
            {
                case NIN_SELECT or NIN_KEYSELECT: t.open(); break;
                case WM_LBUTTONUP when !t.four: t.open(); break;
                case WM_CONTEXTMENU: t.Menu(new POINT { x = (short)(w & 0xFFFF), y = (short)((w >> 16) & 0xFFFF) }); break;
                case WM_RBUTTONUP when !t.four: GetCursorPos(&p); t.Menu(p); break;
            }
            return 0;
        }
        // Explorer started again: the icon added again.
        if (t is not null && m == TaskbarCreated && TaskbarCreated != 0) { t.shown = false; t.Show(); Program.Said("the taskbar is there again"); return 0; }
        // Told to close, as its uninstaller does (installer.iss): SuperCI is gone then, not this window alone.
        if (t is not null && m == WM_CLOSE) { t.close(); return 0; }
        if (t is not null && m == WM_COMMAND) return 0;
        return DefWindowProcW(h, m, w, l);
    }

    public void Dispose()
    {
        var d = new NOTIFYICONDATAW { cbSize = (uint)sizeof(NOTIFYICONDATAW), hWnd = window, uID = 1 };
        Shell_NotifyIconW(NIM_DELETE, &d);
        if (icon != 0) DestroyIcon(icon);
        DestroyWindow(window);
        current = null;
    }
}
