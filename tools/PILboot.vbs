' PIL OS boot desktop launcher (Windows).
' Starts pil.exe --dos-console --window with the arguments passed to this script
' (for example: --boot images/... --cpu 686 --ram 128 --net).
' PILDOS_ENGINE chooses the pil executable.
Set WshShell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")
dir = fso.GetParentFolderName(fso.GetParentFolderName(WScript.ScriptFullName))
WshShell.CurrentDirectory = dir

engine = WshShell.Environment("PROCESS")("PILDOS_ENGINE")
If Len(engine) = 0 Then
    For Each candidate In Array(dir & "\target\release\pil.exe", dir & "\target\debug\pil.exe", dir & "\pil.exe")
        If Len(engine) = 0 And fso.FileExists(candidate) Then engine = candidate
    Next
End If

If Len(engine) = 0 Or Not fso.FileExists(engine) Then
    MsgBox "No PIL engine in " & dir & vbCrLf & vbCrLf & "Build it there first:" & vbCrLf & "cargo build --release --locked", vbCritical, "PIL boot startup error"
    WScript.Quit 1
End If

cmd = Chr(34) & engine & Chr(34) & " --dos-console --window"
For i = 0 To WScript.Arguments.Count - 1
    arg = WScript.Arguments(i)
    cmd = cmd & " " & Chr(34) & Replace(arg, Chr(34), Chr(34) & Chr(34)) & Chr(34)
Next

On Error Resume Next
result = WshShell.Run(cmd, 0, True)
If Err.Number <> 0 Then
    MsgBox "Could not start PIL in " & dir & vbCrLf & Err.Description & vbCrLf & vbCrLf & "Run this command in that folder to see details:" & vbCrLf & cmd, vbCritical, "PIL boot startup error"
ElseIf result <> 0 Then
    MsgBox "PIL exited with code " & result & " in " & dir & vbCrLf & vbCrLf & "Run this command in that folder to see details:" & vbCrLf & cmd, vbCritical, "PIL boot startup error"
End If
WScript.Quit result
