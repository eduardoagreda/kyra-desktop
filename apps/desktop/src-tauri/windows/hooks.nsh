; What Kyra adds to the installer Tauri writes with NSIS. makensis reads this file as UTF-8 only with its mark at
; the start: keep it.

; A file that cannot be written ends the install, instead of being passed over, which with no window is what NSIS does
; by default: a Kyra made of two versions would be left.
AllowSkipFiles off

; Tauri installs for one person in %LOCALAPPDATA%\Kyra, which is where Kyra keeps what is the person's. The program
; goes elsewhere, also when that folder, or one inside it, is chosen or given with /D, however it is written: with `.`
; or `..`, a backslash at the end or a short name. Any other folder is stored written that one way too, as the
; uninstaller compares it with the folder it runs from; what comes out as neither a folder of a disk nor one of the
; network is not, and $INSTDIR stays as it was.
Function KyraProgramFolder
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  StrCpy $0 $INSTDIR
  System::Call 'kernel32::GetFullPathNameW(w r0, i ${NSIS_MAX_STRLEN}, w .r0, p 0)'
  ; The system gives the long names only of what is there: folders that are not are set apart in $2.
  StrCpy $1 $0
  StrCpy $2 ""
  kyra_look:
    StrCpy $3 $1 1 -1
    ${If} $3 == "\"
      StrCpy $1 $1 -1
    ${EndIf}
    System::Call 'kernel32::GetLongPathNameW(w r1, w .r3, i ${NSIS_MAX_STRLEN}) i .r4'
    ${If} $4 = 0
      ${GetParent} "$1" $3
      ; The parent of `\\server` is one backslash: going there would lose the other.
      ${If} $3 != ""
      ${AndIf} $3 != "\"
        StrLen $4 $3
        StrCpy $4 $1 "" $4
        StrCpy $2 "$4$2"
        StrCpy $1 $3
        Goto kyra_look
      ${EndIf}
      StrCpy $3 $1
    ${EndIf}
  StrCpy $0 "$3$2\"
  StrCpy $1 $0 1 1
  StrCpy $2 $0 2
  ${If} $1 != ":"
  ${AndIf} $2 != "\\"
    Goto kyra_done
  ${EndIf}
  StrLen $1 "$LOCALAPPDATA\Kyra\"
  StrCpy $2 $0 $1
  ${If} $2 == "$LOCALAPPDATA\Kyra\"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Kyra"
  ${Else}
    StrCpy $INSTDIR $0 -1
    ; The root of a disk keeps its backslash.
    StrLen $1 $INSTDIR
    ${If} $1 = 2
      StrCpy $INSTDIR "$INSTDIR\"
    ${EndIf}
  ${EndIf}
  kyra_done:
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

; A removal has this mutex from before it deletes anything until it no longer tries to.
!define KYRA_REMOVAL "KyraRemoval"
Var KyraRemoval

; A removal still tries to delete files once Kyra is out of the list of programs: what is installed meanwhile would be
; deleted too. It tries for 10 s; a removal that takes longer than 30 s is not waited for.
Function KyraWaitRemoval
  Push $0
  Push $1
  StrCpy $1 60
  ${Do}
    ; 0x100000 is SYNCHRONIZE, the least that can be asked for.
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "${KYRA_REMOVAL}") p .r0'
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
    IntOp $1 $1 - 1
    ${If} $1 = 0
      ${ExitDo}
    ${EndIf}
    Sleep 500
  ${Loop}
  Pop $1
  Pop $0
FunctionEnd

; The first section, so that it runs before anything is written, and also with /S. It is also before the installer
; works from the program's folder, which then could not be removed.
Section "-KyraProgramFolder"
  Call KyraProgramFolder
  Call KyraWaitRemoval
SectionEnd

; Tauri expands this among the declarations of its pages, after the variable of the page about the version that is
; there. What the function does comes before the pages.
!macro NSIS_HOOK_PREFINISHPAGE
  !define MUI_CUSTOMFUNCTION_GUIINIT KyraGuiInit
  Function KyraGuiInit
    ; So that the page that asks for the folder shows where the program goes.
    Call KyraProgramFolder
    ; Over an older version, not to uninstall it first is chosen beforehand, as its shortcuts and its pin to the
    ; taskbar then stay. $ReinstallPageCheck is Tauri's: 2 is the second choice of that page.
    ; Over this same version, that page's uninstaller runs only when the person chooses "Uninstall Kyra". It is told
    ; so through the environment it starts with; what an installer before this one left there is taken out.
    System::Call 'kernel32::SetEnvironmentVariableW(w "KYRA_SAME_VERSION", p 0)'
    Push $0
    ReadRegStr $0 SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${If} $0 != ""
      nsis_tauri_utils::SemverCompare "${VERSION}" $0
      Pop $0
      ${If} $0 = 1
        StrCpy $ReinstallPageCheck 2
      ${ElseIf} $0 = 0
        System::Call 'kernel32::SetEnvironmentVariableW(w "KYRA_SAME_VERSION", w "1")'
      ${EndIf}
    ${EndIf}
    Pop $0
  FunctionEnd
!macroend

; Puts in $0 the text of the installer's language: 1034 is Spanish, the only other one it has.
!macro KyraText ENGLISH SPANISH
  ${If} $LANGUAGE == 1034
    StrCpy $0 "${SPANISH}"
  ${Else}
    StrCpy $0 "${ENGLISH}"
  ${EndIf}
!macroend

!macro KyraSayNotClosed
  !insertmacro KyraText \
    "Kyra could not be closed, so nothing was changed. Restart the computer and try again." \
    "No se pudo cerrar Kyra, así que no se cambió nada. Reinicia la computadora y vuelve a intentarlo."
  MessageBox MB_OK|MB_ICONSTOP "$0" /SD IDOK
  SetErrorLevel 1
  Abort "$0"
!macroend

; Stops before anything is written when FILE cannot be, rather than leave the program before it new and it old. One
; that just ended may hold its file a moment more, so it is tried for 10 s.
!macro KyraWritable FILE
  ${If} ${FileExists} "${FILE}"
    ; One marked read only cannot be opened to be written, and no restart would change that.
    SetFileAttributes "${FILE}" NORMAL
    StrCpy $1 20
    ${Do}
      ClearErrors
      FileOpen $0 "${FILE}" a
      ${IfNot} ${Errors}
        FileClose $0
        ${ExitDo}
      ${EndIf}
      IntOp $1 $1 - 1
      ${If} $1 = 0
        ; Only the list of details says which file it was; there is nothing to translate.
        DetailPrint "${FILE}"
        !insertmacro KyraSayNotClosed
      ${EndIf}
      Sleep 500
    ${Loop}
  ${EndIf}
!macroend

; A program that runs cannot be written over or deleted. The session service of this version, run from a folder of
; the installer's own, asks Kyra's programs of the folder to end and ends what is left after a wait
; (crates/kyra-os/src/installer). Its exit codes are in crates/kyra-sessiond/src/installer.rs. With neither program in
; the folder there is nothing to end. A helper that cannot run, which nsExec answers as `error`, says nothing and stops
; nothing by itself: the programs that cannot be written over, as those that run, still do.
!macro KyraEnd
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
  ${OrIf} ${FileExists} "$INSTDIR\kyra-sessiond.exe"
    Push $0
    Push $1
    InitPluginsDir
    File "/oname=$PLUGINSDIR\kyra-installer.exe" "${TAURIDIR}\binaries\kyra-sessiond-x86_64-pc-windows-msvc.exe"
    ; With the point, a folder that is the root of a disk does not end in a backslash before the quote.
    nsExec::Exec /TIMEOUT=60000 '"$PLUGINSDIR\kyra-installer.exe" installer running "$INSTDIR\."'
    Pop $0
    ; 0 is nothing running. Anything else asks first, also when it could not be told, but for a helper that did not run:
    ; Kyra may well be closed then. `!=` compares texts, so `error` is not taken for 0.
    ${If} $0 != 0
    ${AndIf} $0 != "error"
      !insertmacro KyraText \
        "Kyra is running. To go on, it has to close, and every open terminal closes with it, along with whatever is running in it." \
        "Kyra está en ejecución. Para continuar tiene que cerrarse, y con ella se cierran todas las terminales abiertas y lo que esté corriendo en ellas."
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$0" /SD IDOK IDOK kyra_go
        SetErrorLevel 1
        Abort
      kyra_go:
      nsExec::Exec /TIMEOUT=60000 '"$PLUGINSDIR\kyra-installer.exe" installer end "$INSTDIR\."'
      Pop $0
      ; `error` is not refused here, where no restart would change it.
      ${If} $0 != 0
      ${AndIf} $0 != "error"
        DetailPrint "installer end: $0"
        !insertmacro KyraSayNotClosed
      ${EndIf}
    ${EndIf}
    !insertmacro KyraWritable "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro KyraWritable "$INSTDIR\kyra-sessiond.exe"
    ; One marked read only is not written over either. It is not tried open, as it may be the one that runs.
    SetFileAttributes "$INSTDIR\uninstall.exe" NORMAL
    Pop $1
    Pop $0
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro KyraEnd
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro KyraEnd
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "${KYRA_REMOVAL}") p .s'
  Pop $KyraRemoval
!macroend

; Notes in $1, and in the list of details, that FILE stays.
!macro KyraStays FILE
  ${If} ${FileExists} "${FILE}"
    DetailPrint "${FILE}"
    StrCpy $1 "$1$\r$\n${FILE}"
  ${EndIf}
!macroend

; Tauri's uninstaller tries once to delete each file and the folder, and passes over what it cannot: what something else
; has open at that moment would stay for ever, with Kyra out of the list of programs. Windows' own Explorer was seen to
; have the app's file open just then. So what is left of Kyra's is tried again for 10 s. Any other file in the folder is
; the person's, and is neither deleted nor waited for. Run where it is, by an installer, the uninstaller cannot delete
; itself: that installer does. Puts in $1 what stays after all, each in a line of its own.
!macro KyraDeleteLeft
  StrCpy $1 ""
  Push $2
  StrCpy $2 20
  ${Do}
    Delete "$INSTDIR\${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\kyra-sessiond.exe"
    ${If} $EXEDIR != $INSTDIR
      Delete "$INSTDIR\uninstall.exe"
    ${EndIf}
    RMDir "$INSTDIR"
    ${IfNot} ${FileExists} "$INSTDIR"
      ${ExitDo}
    ${EndIf}
    StrCpy $0 $INSTDIR
    System::Call 'shlwapi::PathIsDirectoryEmptyW(w r0) i .r0'
    ${If} $0 = 0
    ${AndIfNot} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    ${AndIfNot} ${FileExists} "$INSTDIR\kyra-sessiond.exe"
      ${If} $EXEDIR == $INSTDIR
      ${OrIfNot} ${FileExists} "$INSTDIR\uninstall.exe"
        ${ExitDo}
      ${EndIf}
    ${EndIf}
    IntOp $2 $2 - 1
    ${If} $2 = 0
      !insertmacro KyraStays "$INSTDIR\${MAINBINARYNAME}.exe"
      !insertmacro KyraStays "$INSTDIR\kyra-sessiond.exe"
      ${If} $EXEDIR != $INSTDIR
        !insertmacro KyraStays "$INSTDIR\uninstall.exe"
      ${EndIf}
      ; With none of its files there, it is the folder itself that stays, empty.
      ${If} $1 == ""
        !insertmacro KyraStays "$INSTDIR"
      ${EndIf}
      ${ExitDo}
    ${EndIf}
    Sleep 500
  ${Loop}
  Pop $2
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  Push $0
  Push $1
  !insertmacro KyraDeleteLeft
  ; Before any box, which may be left open.
  System::Call 'kernel32::CloseHandle(p $KyraRemoval)'
  ; Only a person who removes Kyra is told what stays: one that reads it on the way to a new version could delete what
  ; is theirs. An installer runs this uninstaller where it is, from the program's folder; Windows' list of programs, as
  ; a double click, runs it from a copy it makes elsewhere. The one removal a person chooses inside an installer is
  ; "Uninstall Kyra" over the same version (see KyraGuiInit); with /P nobody chose it.
  ReadEnvStr $0 KYRA_SAME_VERSION
  ${If} $PassiveMode = 1
    StrCpy $0 ""
  ${EndIf}
  ${If} $EXEDIR != $INSTDIR
    StrCpy $0 1
  ${EndIf}
  ${If} $UpdateMode <> 1
  ${AndIf} $0 == 1
  ${AndIf} $1 != ""
    !insertmacro KyraText \
      "Kyra was removed, but this could not be deleted and is still there:$1$\r$\n$\r$\nAnother program may be using it. Close that program, or restart the computer, and delete it yourself. What Kyra kept, such as the list of your terminals, stays in $LOCALAPPDATA\Kyra. Delete that folder too if you do not want it." \
      "Kyra se quitó, pero esto no se pudo borrar y sigue ahí:$1$\r$\n$\r$\nPuede que otro programa lo esté usando. Cierra ese programa, o reinicia la computadora, y bórralo tú. Lo que Kyra guardó, como la lista de tus terminales, sigue en $LOCALAPPDATA\Kyra. Borra también esa carpeta si no la quieres."
    MessageBox MB_OK|MB_ICONEXCLAMATION "$0" /SD IDOK
  ${ElseIf} $UpdateMode <> 1
  ${AndIf} $0 == 1
    !insertmacro KyraText \
      "Kyra was removed. What it kept, such as the list of your terminals, stays in $LOCALAPPDATA\Kyra. Delete that folder if you do not want it." \
      "Kyra se quitó. Lo que guardó, como la lista de tus terminales, sigue en $LOCALAPPDATA\Kyra. Borra esa carpeta si no la quieres."
    DetailPrint "$0"
    MessageBox MB_OK|MB_ICONINFORMATION "$0" /SD IDOK
  ${EndIf}
  Pop $1
  Pop $0
!macroend
