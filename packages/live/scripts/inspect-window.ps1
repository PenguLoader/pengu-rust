# The client's window as Win32 sees it, as one line of JSON: the backdrop
# property, DWM's dark and non-client attributes, the reparented Chromium
# window, and any DevTools window. A DevTools title is reported by its shape
# only, never in full: if userinfo leaked, the password would be in it.
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PenguWin {
    public delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr GetPropW(IntPtr hwnd, string name);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr hwnd, int attr, out int value, int size);
    public static int Attribute(IntPtr hwnd, int attr) { int v; return DwmGetWindowAttribute(hwnd, attr, out v, 4) == 0 ? v : -1; }
    // The client keeps several RCLIENT windows, most hidden: the main one is
    // the visible one that holds CEF's browser window.
    public static IntPtr MainClient() {
        IntPtr found = IntPtr.Zero;
        EnumWindows((h, l) => {
            var name = new StringBuilder(64);
            GetClassNameW(h, name, name.Capacity);
            if (name.ToString() == "RCLIENT" && IsWindowVisible(h)
                && FindWindowExW(h, IntPtr.Zero, "CefBrowserWindow", null) != IntPtr.Zero) {
                found = h;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }
    public static string[] Titles(string prefix) {
        var found = new System.Collections.Generic.List<string>();
        EnumWindows((h, l) => {
            var text = new StringBuilder(1024);
            GetWindowTextW(h, text, text.Capacity);
            if (text.ToString().StartsWith(prefix)) found.Add(text.ToString());
            return true;
        }, IntPtr.Zero);
        return found.ToArray();
    }
}
'@
$client = [PenguWin]::MainClient()
$found = $client -ne [IntPtr]::Zero
$devtools = @([PenguWin]::Titles('League Client DevTools - ') | ForEach-Object {
    [pscustomobject]@{
        userinfo = ($_ -match '://[^/]*@') -or ($_ -match 'riot:')
        # Digits masked, so a port or a password-like run never shows.
        shape = ($_ -replace '\d', '#')
    }
})
$cef = if ($found) { [PenguWin]::FindWindowExW($client, [IntPtr]::Zero, 'CefBrowserWindow', $null) } else { [IntPtr]::Zero }
[pscustomobject]@{
    client = $found
    backdrop = if ($found) { [PenguWin]::GetPropW($client, 'BackdropType').ToInt64() } else { $null }
    dark = if ($found) { [PenguWin]::Attribute($client, 20) } else { $null }
    ncrendering = if ($found) { [PenguWin]::Attribute($client, 1) } else { $null }
    chromiumIsChild = if ($found) { [PenguWin]::FindWindowExW($client, [IntPtr]::Zero, 'Chrome_WidgetWin_0', $null) -ne [IntPtr]::Zero } else { $null }
    cefWindowVisible = if ($cef -ne [IntPtr]::Zero) { [PenguWin]::IsWindowVisible($cef) } else { $null }
    devtools = $devtools
} | ConvertTo-Json -Compress -Depth 4
