; What the installer does besides the script Tauri generates.
;
; The folder "whisper" holds Python with its packages. It is replaced and removed as a whole: files of two versions
; must not mix, and Python adds files of its own that the uninstaller does not know. The file set.json in it says that
; the folder is ours.

; When somebody holds a file, the installer asks whether to try again or to stop. A third answer, to leave the file out, would
; make an app of two versions that passes for a whole one.
AllowSkipFiles off

; The app starts the installer of an update with /P: a small window with a bar and no questions. Like the window of the app
; it is not seen on a shared screen, and it has no button in the taskbar.
!define MUI_CUSTOMFUNCTION_GUIINIT WwtHideFromOthers
Function WwtHideFromOthers
  ClearErrors
  ${GetOptions} $CMDLINE "/P" $R9
  ${IfNot} ${Errors}
    ; WDA_EXCLUDEFROMCAPTURE
    System::Call 'user32::SetWindowDisplayAffinity(p $HWNDPARENT, i 0x11)'
    ; WS_EX_TOOLWINDOW instead of WS_EX_APPWINDOW
    System::Call 'user32::GetWindowLong(p $HWNDPARENT, i -20) i .R9'
    IntOp $R9 $R9 & 0xFFFBFFFF
    IntOp $R9 $R9 | 0x80
    System::Call 'user32::SetWindowLong(p $HWNDPARENT, i -20, i R9)'
  ${EndIf}
FunctionEnd

; The folder of the update, where the app and the installer leave marks for each other. Empty until an update begins.
Var WwtUpdate

; An update has stopped half-way, and the person closes its window. If the app was to open in the end, or somebody has opened it
; meanwhile, it opens now and says that the update did not work. The mark tells it that this installer, which is still there,
; changes nothing any more.
Function .onInstFailed
  ${If} $WwtUpdate != ""
    FileOpen $R9 "$WwtUpdate\failed" w
    FileClose $R9
    ClearErrors
    ${GetOptions} $CMDLINE "/R" $R9
    ${IfNot} ${Errors}
    ${OrIf} ${FileExists} "$WwtUpdate\opened"
      Call RunMainBinary
    ${EndIf}
  ${EndIf}
FunctionEnd

; Closes the app, waits for its speech process and removes the folder. The generated script asks about a running app
; only after these hooks, so the question is asked here: a person who refuses stops with nothing changed.
!macro WWT_REMOVE_WHISPER
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} ${FileExists} "$INSTDIR\whisper\set.json"
    ; The speech process ends by itself after the app. Its program cannot be deleted while it runs. After 10 s
    ; whatever still runs exactly this file is closed; any other python.exe is left alone.
    StrCpy $R9 0
    ${Do}
      Delete "$INSTDIR\whisper\python.exe"
      ${IfNot} ${FileExists} "$INSTDIR\whisper\python.exe"
        ${ExitDo}
      ${EndIf}
      ${If} $R9 = 20
        !insertmacro RestartManager_StartSession $R0
        ${If} $R0 != ""
          !insertmacro RestartManager_RegisterFile $R0 "$INSTDIR\whisper\python.exe"
          !insertmacro RestartManager_Shutdown $R0
          !insertmacro RestartManager_EndSession $R0
        ${EndIf}
      ${EndIf}
      ${If} $R9 > 24
        ${ExitDo}
      ${EndIf}
      IntOp $R9 $R9 + 1
      Sleep 500
    ${Loop}
    ; The packages go first: if this is cut short, set.json is still there, and the folder is still known as ours.
    RMDir /r "$INSTDIR\whisper\Lib"
    RMDir /r "$INSTDIR\whisper"
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ${If} $PassiveMode = 1
    StrCpy $WwtUpdate "$LOCALAPPDATA\${BUNDLEID}\update"
  ${EndIf}
  ${DirState} "$INSTDIR\whisper" $R9
  ${If} $R9 = 1
  ${AndIfNot} ${FileExists} "$INSTDIR\whisper\set.json"
    StrCpy $R8 "В этой папке уже есть чужая папка whisper. Выбери для While We Talk другую папку."
    ${If} $LANGUAGE = ${LANG_ENGLISH}
      StrCpy $R8 "This folder already has a folder named whisper that is not ours. Choose another folder for While We Talk."
    ${EndIf}
    MessageBox MB_OK|MB_ICONSTOP "$R8" /SD IDOK
    Abort "$R8"
  ${EndIf}
  !insertmacro WWT_REMOVE_WHISPER
  ; What Python compiled from the old files lies with the data of the app. Python would go on using a compiled file that
  ; was cut short by a power failure, and one of another version: some packages give all their files the same date.
  RMDir /r "$LOCALAPPDATA\${BUNDLEID}\whisper\cache"
  ; The mark comes first: an installation that is cut short leaves a folder the next one may replace.
  CreateDirectory "$INSTDIR\whisper"
  FileOpen $R9 "$INSTDIR\whisper\set.json" w
  FileClose $R9
!macroend

; The last step. The app goes by these marks: STARTED, OPENED and FAILED in update.rs.
!macro NSIS_HOOK_POSTINSTALL
  ; Everything is in its place.
  Delete "$LOCALAPPDATA\${BUNDLEID}\update\started"
  ; The app was opened while its files were being changed, and it went away. With /R the script opens it anyway.
  ${If} $PassiveMode = 1
  ${AndIf} ${FileExists} "$LOCALAPPDATA\${BUNDLEID}\update\opened"
    Delete "$LOCALAPPDATA\${BUNDLEID}\update\opened"
    ClearErrors
    ${GetOptions} $CMDLINE "/R" $R9
    ${If} ${Errors}
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro WWT_REMOVE_WHISPER
!macroend

; A file that another program holds, an antivirus for example, stays with its folder. The folder keeps its mark then:
; otherwise the next installation would take it for a foreign one and refuse.
!macro NSIS_HOOK_POSTUNINSTALL
  ${DirState} "$INSTDIR\whisper" $R9
  ${If} $R9 = 1
    FileOpen $R9 "$INSTDIR\whisper\set.json" w
    FileClose $R9
  ${EndIf}
!macroend
