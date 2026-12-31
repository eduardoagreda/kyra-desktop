; What Kyra adds to the installer Tauri writes with NSIS. makensis reads this file as UTF-8 only with its mark at
; the start: keep it.

; Tauri installs for one person in %LOCALAPPDATA%\Kyra, which is where Kyra keeps what is the person's. The program
; goes elsewhere, also when that folder is chosen or given with /D.
!macro KyraProgramFolder
  ${If} $INSTDIR == "$LOCALAPPDATA\Kyra"
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Kyra"
  ${EndIf}
!macroend

; The first section, so that it runs before anything is written, and also with /S.
Section "-KyraProgramFolder"
  !insertmacro KyraProgramFolder
SectionEnd

; Before the pages, so that the one that asks for the folder shows where it goes.
!define MUI_CUSTOMFUNCTION_GUIINIT KyraGuiInit
Function KyraGuiInit
  !insertmacro KyraProgramFolder
FunctionEnd

; Puts in $0 the text of the installer's language: 1034 is Spanish, the only other one it has.
!macro KyraText ENGLISH SPANISH
  ${If} $LANGUAGE == 1034
    StrCpy $0 "${SPANISH}"
  ${Else}
    StrCpy $0 "${ENGLISH}"
  ${EndIf}
!macroend

; A program that runs cannot be written over or deleted. The session service of this version, run from a folder of
; the installer's own, asks Kyra's programs of the folder to end and ends what is left after a wait
; (crates/kyra-os/src/installer). Its exit codes are in crates/kyra-sessiond/src/installer.rs.
!macro KyraEnd
  Push $0
  InitPluginsDir
  File "/oname=$PLUGINSDIR\kyra-installer.exe" "${TAURIDIR}\binaries\kyra-sessiond-x86_64-pc-windows-msvc.exe"
  ; With the point, a folder that is the root of a disk does not end in a backslash before the quote.
  nsExec::Exec /TIMEOUT=60000 '"$PLUGINSDIR\kyra-installer.exe" installer running "$INSTDIR\."'
  Pop $0
  ; 0 is nothing running. Anything else asks first, also when it could not be told.
  ${If} $0 != 0
    !insertmacro KyraText \
      "Kyra is running. To go on, it has to close, and every open terminal closes with it, along with whatever is running in it." \
      "Kyra está en ejecución. Para continuar tiene que cerrarse, y con ella se cierran todas las terminales abiertas y lo que esté corriendo en ellas."
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "$0" /SD IDOK IDOK kyra_go
      SetErrorLevel 1
      Abort
    kyra_go:
    nsExec::Exec /TIMEOUT=60000 '"$PLUGINSDIR\kyra-installer.exe" installer end "$INSTDIR\."'
    Pop $0
    ${If} $0 != 0
      !insertmacro KyraText \
        "Kyra could not be closed, so nothing was changed. Restart the computer and try again." \
        "No se pudo cerrar Kyra, así que no se cambió nada. Reinicia la computadora y vuelve a intentarlo."
      MessageBox MB_OK|MB_ICONSTOP "$0" /SD IDOK
      SetErrorLevel 1
      Abort "$0"
    ${EndIf}
  ${EndIf}
  Pop $0
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro KyraEnd
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro KyraEnd
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    Push $0
    !insertmacro KyraText \
      "Kyra was removed. What it kept, such as the list of your terminals, stays in $LOCALAPPDATA\Kyra. Delete that folder if you do not want it." \
      "Kyra se quitó. Lo que guardó, como la lista de tus terminales, sigue en $LOCALAPPDATA\Kyra. Borra esa carpeta si no la quieres."
    DetailPrint "$0"
    MessageBox MB_OK|MB_ICONINFORMATION "$0" /SD IDOK
    Pop $0
  ${EndIf}
!macroend
