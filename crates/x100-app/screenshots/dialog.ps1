# Drives the Windows file dialog that "+" opens under WSL, through window messages rather than
# input, so nothing reaches any other window on the desktop. It acts only on the one window titled
# "Attach files" whose powershell.exe opens an OpenFileDialog: the dialog the app started.
#
# Usage: powershell.exe -NoProfile -ExecutionPolicy Bypass -File dialog.ps1 -Action find|choose|close
#          [-Folder WINDOWS_FOLDER -Names '"a.png" "b.md"']
# find prints the dialog's window and exits 2 while there is none; choose opens the folder, then
# chooses the files in it; close cancels the dialog.
param([string]$Action, [string]$Folder, [string]$Names)
Add-Type -Namespace X100 -Name Dialog -MemberDefinition @'
public delegate bool Each(System.IntPtr h, System.IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(Each each, System.IntPtr l);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(System.IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr h, out uint pid);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);
[DllImport("user32.dll")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern System.IntPtr SendMessage(System.IntPtr h, uint m, System.IntPtr w, string l);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern System.IntPtr FindWindowEx(System.IntPtr p, System.IntPtr after, string c, string t);
[DllImport("user32.dll")] public static extern System.IntPtr GetDlgItem(System.IntPtr h, int id);
'@
$found = New-Object System.Collections.ArrayList
[X100.Dialog]::EnumWindows({
    param($h, $l)
    $title = New-Object System.Text.StringBuilder 256
    [void][X100.Dialog]::GetWindowText($h, $title, 256)
    if ($title.ToString() -ceq 'Attach files') { [void]$found.Add($h) }
    $true
  }, [IntPtr]::Zero) | Out-Null
if ($found.Count -ne 1) { "dialogs titled 'Attach files': $($found.Count)"; exit 2 }
$h = $found[0]
[uint32]$id = 0
[void][X100.Dialog]::GetWindowThreadProcessId($h, [ref]$id)
$process = Get-CimInstance Win32_Process -Filter "ProcessId = $id"
if ($process.Name -ne 'powershell.exe' -or $process.CommandLine -notlike '*OpenFileDialog*') {
  "not the app's dialog: $($process.Name)"
  exit 3
}
$WM_CLOSE = 0x10; $WM_SETTEXT = 0x0C; $BM_CLICK = 0xF5
switch ($Action) {
  'find' { "dialog window $h of powershell.exe $id, visible: $([X100.Dialog]::IsWindowVisible($h))" }
  'close' { [void][X100.Dialog]::PostMessage($h, $WM_CLOSE, [IntPtr]::Zero, [IntPtr]::Zero); 'closed' }
  'choose' {
    $box = [X100.Dialog]::FindWindowEx($h, [IntPtr]::Zero, 'ComboBoxEx32', $null)
    $box = [X100.Dialog]::FindWindowEx($box, [IntPtr]::Zero, 'ComboBox', $null)
    $name = [X100.Dialog]::FindWindowEx($box, [IntPtr]::Zero, 'Edit', $null)
    if ($name -eq [IntPtr]::Zero) { 'no file name field'; exit 4 }
    $open = [X100.Dialog]::GetDlgItem($h, 1)
    [void][X100.Dialog]::SendMessage($name, $WM_SETTEXT, [IntPtr]::Zero, $Folder)
    [void][X100.Dialog]::PostMessage($open, $BM_CLICK, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 1500
    [void][X100.Dialog]::SendMessage($name, $WM_SETTEXT, [IntPtr]::Zero, $Names)
    [void][X100.Dialog]::PostMessage($open, $BM_CLICK, [IntPtr]::Zero, [IntPtr]::Zero)
    'chosen'
  }
}
