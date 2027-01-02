# SuperCI for Windows, used as a person uses it, on a Windows machine with a desktop (never your own: it opens and quits
# SuperCI, starts Explorer again, moves the pointer and clicks): opened and opened again, with its window closed, minimized
# or behind another; opened at sign-in; its icon there again after Explorer starts again; the icon pressed with the mouse,
# from the keyboard and by a screen reader; a link of the dashboard's, and this PC let in from it. Each time what must be
# there is: a window in front and wholly on a screen, or a menu that takes a click; and what is left to do until jobs come.
#   powershell -File apps\windows\smoke.ps1 PATH\TO\SuperCI.exe [FOLDER FOR PICTURES]
param([Parameter(Mandatory)][string]$App, [string]$Snaps = "snaps")
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Win {
  public delegate bool Each(IntPtr h, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] public struct ICON { public int cbSize; public IntPtr hWnd; public int uID; public Guid guidItem; }
  [DllImport("user32.dll")] static extern bool EnumWindows(Each e, IntPtr l);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int how);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowEx(IntPtr parent, IntPtr after, string cls, string name);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("shell32.dll")] static extern int Shell_NotifyIconGetRect(ref ICON i, out RECT r);
  public static string Class(IntPtr h) { var s = new StringBuilder(200); GetClassName(h, s, 200); return s.ToString(); }
  public static uint Of(IntPtr h) { uint p; GetWindowThreadProcessId(h, out p); return p; }
  public static List<IntPtr> All(uint pid) { var a = new List<IntPtr>(); EnumWindows((h, l) => { if (Of(h) == pid) a.Add(h); return true; }, IntPtr.Zero); return a; }
  // What the icon belongs to: a window of its own, on the desktop or (up to 0.33.1) only for messages.
  public static IntPtr Tray() { var h = FindWindowEx(IntPtr.Zero, IntPtr.Zero, "SuperCI.Tray", null); return h != IntPtr.Zero ? h : FindWindowEx(new IntPtr(-3), IntPtr.Zero, "SuperCI.Tray", null); }
  public static bool Icon(out RECT r) { r = new RECT(); var h = Tray(); if (h == IntPtr.Zero) return false; var i = new ICON { hWnd = h, uID = 1 }; i.cbSize = Marshal.SizeOf(typeof(ICON)); return Shell_NotifyIconGetRect(ref i, out r) == 0; }
  public static void Click(int x, int y, bool right) { SetCursorPos(x, y); System.Threading.Thread.Sleep(200); mouse_event(right ? 8u : 2u, 0, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(60); mouse_event(right ? 16u : 4u, 0, 0, 0, UIntPtr.Zero); }
  public static void Key(params byte[] ks) { foreach (var k in ks) { keybd_event(k, 0, 0, UIntPtr.Zero); System.Threading.Thread.Sleep(40); } Array.Reverse(ks); foreach (var k in ks) { keybd_event(k, 0, 2, UIntPtr.Zero); System.Threading.Thread.Sleep(40); } }
}
"@
[void][Win]::SetProcessDPIAware()
$App = (Resolve-Path $App).Path
New-Item -ItemType Directory -Force $Snaps | Out-Null
$failed = @(); $script:at = ""; $script:pictures = 0

# --- What there is to see
function Its { Get-Process SuperCI -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $App } | Sort-Object StartTime | Select-Object -First 1 }
function Window {
  $p = Its; if (-not $p) { return }
  foreach ($h in [Win]::All($p.Id)) {
    if (-not [Win]::IsWindowVisible($h) -or [Win]::IsIconic($h)) { continue }
    $r = New-Object Win+RECT; [void][Win]::GetWindowRect($h, [ref]$r)
    if (($r.Right - $r.Left) -gt 300 -and [Win]::Class($h) -like "WinUI*") { return [pscustomobject]@{ H = $h; R = $r } }
  }
}
function Whole($w) { $s = [System.Windows.Forms.SystemInformation]::VirtualScreen; $w -and $w.R.Left -ge $s.Left - 8 -and $w.R.Top -ge $s.Top - 8 -and $w.R.Right -le $s.Right + 8 -and $w.R.Bottom -le $s.Bottom + 8 }
function Front($w) { $w -and [Win]::GetForegroundWindow() -eq $w.H }
function Icon { $r = New-Object Win+RECT; if ([Win]::Icon([ref]$r)) { $r } }
# (Its menu: Windows' own, a window of its class.)
function Menu { $p = Its; if ($p) { [Win]::All($p.Id) | Where-Object { [Win]::Class($_) -eq "#32768" -and [Win]::IsWindowVisible($_) } | Select-Object -First 1 } }

function Wait([double]$s, [scriptblock]$until) { $end = (Get-Date).AddSeconds($s); while ((Get-Date) -lt $end) { if (& $until) { return $true }; Start-Sleep -Milliseconds 150 }; [bool](& $until) }
function Say($what) { $script:at = $what; Write-Host "`n$what" }
function Must($what, $ok) {
  if ($ok) { Write-Host "  ok   $what"; return }
  Write-Host "  NOT  $what"
  $script:failed += "$($script:at): $what"
  $p = Its
  if ($p) { foreach ($h in [Win]::All($p.Id)) { $r = New-Object Win+RECT; [void][Win]::GetWindowRect($h, [ref]$r); if ([Win]::IsWindowVisible($h)) { Write-Host "       a window $([Win]::Class($h)) at $($r.Left),$($r.Top) $($r.Right-$r.Left)x$($r.Bottom-$r.Top), minimized $([Win]::IsIconic($h))" } } }
  $f = [Win]::GetForegroundWindow(); Write-Host "       in front: $([Win]::Class($f)) of $((Get-Process -Id ([Win]::Of($f)) -ErrorAction SilentlyContinue).ProcessName)"
}
function Picture($name) {
  $script:pictures++
  $s = [System.Windows.Forms.SystemInformation]::VirtualScreen
  $b = New-Object System.Drawing.Bitmap $s.Width, $s.Height
  $g = [System.Drawing.Graphics]::FromImage($b)
  try { $g.CopyFromScreen($s.Left, $s.Top, 0, 0, $b.Size); $b.Save((Join-Path (Resolve-Path $Snaps) "$($script:pictures)-$name.png")) } catch { Write-Host "  (no picture: $_)" } finally { $g.Dispose(); $b.Dispose() }
}

# --- What a person does
function Open([string[]]$with) { if ($with) { Start-Process $App -ArgumentList $with } else { Start-Process $App } }
# (Quit from its menu needs the menu: stopped, as signing out stops it.)
function Stop { $p = Its; if ($p) { Stop-Process -Id $p.Id -Force; [void](Wait 10 { -not (Its) }) }; Start-Sleep 1 }
# (Another program's window in front, over all of the screen: made here, as Windows' own differ from one Windows to the next.)
$script:other = $null
function Behind {
  if (-not $script:other -or $script:other.HasExited) {
    $script:other = Start-Process powershell -PassThru -WindowStyle Hidden -ArgumentList "-NoProfile", "-Command", "`"Add-Type -AssemblyName System.Windows.Forms; `$f = New-Object System.Windows.Forms.Form -Property @{ Text = 'Another program'; WindowState = 'Maximized' }; [System.Windows.Forms.Application]::Run(`$f)`""
    [void](Wait 20 { Other })
  }
  $h = Other; if ($h) { [void][Win]::ShowWindow($h, 6); Start-Sleep -Milliseconds 300; [void][Win]::ShowWindow($h, 3) }
  Start-Sleep 1
}
function Other { if ($script:other) { [Win]::All($script:other.Id) | Where-Object { [Win]::IsWindowVisible($_) -and [Win]::Class($_) -like "WindowsForms*" } | Select-Object -First 1 } }
$root = [System.Windows.Automation.AutomationElement]::RootElement
function Find($words, $in = $root) {
  $all = $in.FindAll([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))
  foreach ($e in $all) { try { if ($e.Current.Name -like "$words*") { return $e } } catch { } }
}
# Its icon in the taskbar, as a screen reader finds it (or among the hidden ones, which are opened first).
function Seen {
  $bar = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, "Shell_TrayWnd")))
  if (-not $bar) { return }
  $e = Find "SuperCI" $bar; if ($e) { return $e }
  $more = Find "Show Hidden Icons" $bar; if (-not $more) { return }
  $more.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke(); Start-Sleep 1
  $over = $root.FindFirst([System.Windows.Automation.TreeScope]::Children, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ClassNameProperty, "TopLevelWindowForOverflowXamlIsland")))
  if ($over) { Find "SuperCI" $over }
}
# (Windows keeps a new icon among the hidden ones until it is taken out; as a person does in Settings.)
function Promote { Get-ChildItem "HKCU:\Control Panel\NotifyIconSettings" -ErrorAction SilentlyContinue | Where-Object { (Get-ItemProperty $_.PSPath).ExecutablePath -like "*SuperCI.exe" } | ForEach-Object { Set-ItemProperty $_.PSPath IsPromoted 1 }; Start-Sleep 2 }

# --- Used
if (Its) { Write-Host "SuperCI runs on this PC already: not on a computer of somebody's."; exit 2 }
Write-Host "$([Environment]::OSVersion.VersionString), screen $([System.Windows.Forms.SystemInformation]::VirtualScreen), Explorer $((Get-Process explorer -ErrorAction SilentlyContinue | Measure-Object).Count)"

Say "Opened"
Open
Must "its window is wholly on a screen" (Wait 40 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })
Must "its icon is in the taskbar" (Wait 10 { [bool](Icon) })
Start-Sleep 2; Picture "opened"

Say "Its window closed, and SuperCI opened again"
[void][Win]::PostMessage((Window).H, 0x10, 0, 0)
Must "the window is gone" (Wait 5 { -not (Window) })
Must "SuperCI is still there" ([bool](Its))
Open
Must "it is back" (Wait 15 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })

Say "Its window minimized, and SuperCI opened again"
[void][Win]::ShowWindow((Window).H, 6)
Must "the window is gone" (Wait 5 { -not (Window) })
Start-Sleep 1
Open
Must "it is back" (Wait 15 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })
Picture "minimized-back"

Say "Another program over it, and SuperCI opened again"
Behind
Must "another is in front" (-not (Front (Window)))
Open
Must "SuperCI is in front" (Wait 15 { Front (Window) })
Picture "behind-back"

# (The address in its pairing dialog.)
function Asks($address) {
  $w = Window; if (-not $w) { return $false }
  $edits = [System.Windows.Automation.AutomationElement]::FromHandle($w.H).FindAll([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Edit)))
  foreach ($x in $edits) { try { if ($x.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq $address) { return $true } } catch { } }
  $false
}
# Words its window shows, by how they begin; and a button of its, pressed.
function Shows($words) {
  $w = Window; if (-not $w) { return $false }
  $texts = [System.Windows.Automation.AutomationElement]::FromHandle($w.H).FindAll([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)))
  foreach ($x in $texts) { try { if ($x.Current.Name -like "$words*") { return $true } } catch { } }
  $false
}
function Its-Button($words) { $w = Window; if ($w) { Find $words ([System.Windows.Automation.AutomationElement]::FromHandle($w.H)) } }
function Press($words) { $b = Its-Button $words; if ($b) { $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }; [bool]$b }
Say "A link of the dashboard's, with SuperCI minimized"
if (Window) { [void][Win]::ShowWindow((Window).H, 6) }
Start-Sleep 1
Start-Process "superci://join?plane=https%3A%2F%2Fsuperci.example.com"
Must "its window is there" (Wait 15 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })
Must "asking to pair with that address" (Wait 10 { Asks "https://superci.example.com" })
Picture "link"

Say "Another link, with that dialog still open"
Start-Process "superci://join?plane=https%3A%2F%2Fci.example.org"
Must "it asks with the new address" (Wait 15 { Asks "https://ci.example.org" })
Must "SuperCI is still there" ([bool](Its))
Stop

# (Issue 336: beside the fixtures' stand-in for superci-host, which is let in by a workspace not connected to GitHub yet.)
if ($env:SUPERCI_HOST_PROGRAM) {
  Say "A workspace that does not answer"
  Start-Process "superci://join?plane=https%3A%2F%2Fgone.example.com"
  Must "asking to pair with that address" (Wait 40 { Asks "https://gone.example.com" })
  Start-Sleep 1
  Must "its button takes a press" (Press "Get pairing code")
  Must "it says why" (Wait 15 { Shows "The control plane at https://gone.example.com did not answer." })
  Must "with what was typed" (Asks "https://gone.example.com")
  Must "and its button to try again" ([bool](Its-Button "Get pairing code") -and (Its-Button "Get pairing code").Current.IsEnabled)
  Picture "not-let-in"
  Must "which asks once more" ((Press "Get pairing code") -and (Wait 5 { Shows "Waiting for approval" }))
  Stop

  Say "Let in by a workspace that is not connected to GitHub yet"
  $its = Join-Path $env:SUPERCI_HOME host
  $kept = @{}; foreach ($f in "host.json", "status.json") { $kept[$f] = [IO.File]::ReadAllText((Join-Path $its $f)) }
  Start-Process "superci://join?plane=https%3A%2F%2Fsuperci.example.com"
  Must "asking to pair with that address" (Wait 40 { Asks "https://superci.example.com" })
  Start-Sleep 1
  Must "its button takes a press" (Press "Get pairing code")
  Must "the code to approve shows" (Wait 10 { Shows "WXYZ-2345" })
  Picture "code"
  Must "then that this PC is in" (Wait 20 { Shows "This PC is in Acme" })
  Must "with what is left to do" (Shows "Acme is not connected to GitHub yet")
  Must "and the button that does it" ([bool](Its-Button "Connect GitHub"))
  Picture "let-in"
  Must "put off, the dialog closes" ((Press "Later") -and (Wait 6 { -not (Shows "This PC is in Acme") }))
  Must "its window says that no jobs come yet" (Wait 6 { Shows "No jobs can come yet" })
  Must "and why" ((Shows "Acme is not connected to GitHub yet") -and [bool](Its-Button "Connect GitHub"))
  Picture "no-jobs-yet"
  Stop
  foreach ($f in $kept.Keys) { [IO.File]::WriteAllText((Join-Path $its $f), $kept[$f]) }
}

# (As SuperCI up to 0.33.1 set a PC of 16 GB: a private repository's job takes 8 GB, and gets no room.)
Say "The dashboard's link for what a job gets here, on a PC that gives it too little"
function Link-To($words) {
  $w = Window; if (-not $w) { return }
  $all = [System.Windows.Automation.AutomationElement]::FromHandle($w.H).FindAll([System.Windows.Automation.TreeScope]::Descendants, (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)))
  foreach ($x in $all) { try { if ($x.Current.Name -like "$words*" -and -not $x.Current.IsOffscreen) { return $x } } catch { } }
}
$set = Join-Path $env:APPDATA "SuperCI\app.json"
$had = if (Test-Path $set) { [IO.File]::ReadAllText($set) }
New-Item -ItemType Directory -Force (Split-Path $set) | Out-Null
[IO.File]::WriteAllText($set, '{"totalCPUs":2,"totalMemoryGB":7,"cpus":2,"memoryGB":7,"jobs":1,"diskGB":14,"totalDiskGB":60}')
Start-Process "superci://resources"
Must "its window is wholly on a screen" (Wait 40 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })
Must "at how much a job gets" (Wait 15 { Shows "How many jobs fit at once" })
$room = "Allow 8 GB of memory per job"
if ((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory -ge 8GB) {
  Must "with the way to give it enough" (Wait 6 { [bool](Link-To $room) })
  Must "and why" (Shows "A job from a private repository needs 8 GB of memory. You allow 7 GB per job.")
  Start-Sleep 1
  Picture "too-little"
  $b = Link-To $room; if ($b) { $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
  # (Its stand-in host has no disk left for a job: that is what is said now.)
  Must "taken, only the disk is short" (Wait 6 { -not (Link-To $room) -and (Shows "12 GB is free on this disk") })
  Must "and it can be saved" (Press "Save")
  Must "which keeps it" (Wait 10 { (([IO.File]::ReadAllText($set)) | ConvertFrom-Json).memoryGB -eq 8 })
  Picture "room-made"
}
Stop
if ($had) { [IO.File]::WriteAllText($set, $had) } else { Remove-Item $set -ErrorAction SilentlyContinue }

Say "A link that starts SuperCI"
Start-Process "superci://join?plane=https%3A%2F%2Fsuperci.example.com"
Must "its window is wholly on a screen" (Wait 40 { Whole (Window) })
Must "and in front" (Wait 5 { Front (Window) })
Must "asking to pair with that address" (Wait 15 { Asks "https://superci.example.com" })
Picture "started-by-link"

Say "Quit from its menu, with that dialog still open"
Promote
$i = Icon
if ($i) { [Win]::Click([int](($i.Left + $i.Right) / 2), [int](($i.Top + $i.Bottom) / 2), $true) }
Must "its menu opens" (Wait 6 { [bool](Menu) })
# (Its last entry, clicked as a person does.)
$m = Menu
if ($m) { $r = New-Object Win+RECT; [void][Win]::GetWindowRect($m, [ref]$r); Start-Sleep -Milliseconds 500; [Win]::Click([int](($r.Left + $r.Right) / 2), $r.Bottom - 16, $false) }
# (While jobs run on this PC, as beside the fixtures' stand-in for superci-host, it asks first what of them.)
function Asked { $w = Window; if ($w) { Find "Stop Jobs and Quit" ([System.Windows.Automation.AutomationElement]::FromHandle($w.H)) } }
[void](Wait 10 { -not (Its) -or (Asked) })
$stop = Asked
if ($env:SUPERCI_HOST_PROGRAM) { Must "it asks what of the jobs that run" ([bool]$stop) }
if ($stop) { Start-Sleep 1; Picture "quit-asks"; $stop.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke() }
Must "SuperCI quits" (Wait 15 { -not (Its) })
Stop

Say "Opened by Windows at sign-in"
Open "--background"
Must "its icon is in the taskbar" (Wait 40 { [bool](Icon) })
Start-Sleep 3
Must "no window is" (-not (Window))
Picture "sign-in"
Promote

Say "Its icon pressed with the mouse"
$i = Icon
[Win]::Click([int](($i.Left + $i.Right) / 2), [int](($i.Top + $i.Bottom) / 2), $false)
Must "its window opens" (Wait 10 { Whole (Window) })
Must "in front" (Wait 5 { Front (Window) })
Picture "icon-pressed"
if (Window) { [void][Win]::PostMessage((Window).H, 0x10, 0, 0); [void](Wait 5 { -not (Window) }) }

Say "Its icon pressed with the other button"
$i = Icon
[Win]::Click([int](($i.Left + $i.Right) / 2), [int](($i.Top + $i.Bottom) / 2), $true)
Must "its menu opens" (Wait 6 { [bool](Menu) })
Start-Sleep 1; Picture "menu"
[Win]::Key(0x1B)
Must "Escape closes it" (Wait 4 { -not (Menu) })
Start-Sleep 1
Must "and it stays closed" (-not (Menu))
if (Menu) { [Win]::Key(0x1B); Start-Sleep 1 }

Say "Its icon pressed by a screen reader, and from the keyboard"
$e = Seen
Must "it is found, by its name" ([bool]$e)
if ($e) {
  Write-Host "       (it says: $($e.Current.Name))"
  $e.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
  Must "pressed, its window opens" (Wait 10 { Whole (Window) })
  if (Window) { [void][Win]::PostMessage((Window).H, 0x10, 0, 0); [void](Wait 5 { -not (Window) }) }
  $e = Seen
  if ($e) { $e.SetFocus(); Start-Sleep -Milliseconds 500; [Win]::Key(0x0D); Must "with Enter, its window opens" (Wait 10 { Whole (Window) }) }
  if (Window) { [void][Win]::PostMessage((Window).H, 0x10, 0, 0); [void](Wait 5 { -not (Window) }) }
}

Say "Explorer started again"
Stop-Process -Name explorer -Force
[void](Wait 20 { Get-Process explorer -ErrorAction SilentlyContinue })
if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer }
Must "the icon is back" (Wait 45 { [bool](Icon) })
Start-Sleep 3; Picture "explorer-again"
Stop

if ($script:other -and -not $script:other.HasExited) { Stop-Process -Id $script:other.Id -Force }
Write-Host ""
if ($failed.Count) { Write-Host "$($failed.Count) not as it must be:"; $failed | ForEach-Object { Write-Host "  $_" }; exit 1 }
Write-Host "SuperCI for Windows opened every time, and its icon could be used every time."
