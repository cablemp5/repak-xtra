!include nsDialogs.nsh
!define CleanupSource "${__FILEDIR__}\uninstall.ps1"
!define FreeFolderSource "${__FILEDIR__}\free-folder.ps1" ; installer.nsi RepakxtraCheckAppClosed
Var Copies
Var GameBox
Var DataBox
Var GameChoice
Var DataChoice


Function un.RunCleanup
  InitPluginsDir
  File "/oname=$PLUGINSDIR\uninstall.ps1" "${CleanupSource}"
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$PLUGINSDIR\uninstall.ps1" -App "${MAINBINARYNAME}" -Product "${PRODUCTNAME}" -Install "$INSTDIR" -Mode "$R5" -Game $GameChoice -Data $DataChoice'
  Pop $R6
  Pop $R7
FunctionEnd

Function un.Options
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    Abort
  ${EndIf}
  StrCpy $GameChoice 0
  StrCpy $DataChoice 0
  StrCpy $R5 "Check"
  Call un.RunCleanup
  StrCpy $Copies "unknown"
  ${If} $R6 == "0"
    StrCpy $Copies $R7
  ${EndIf}
  !insertmacro MUI_HEADER_TEXT "Uninstall ${PRODUCTNAME}" "Choose what to remove from this PC."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    SetErrorLevel 2
    Quit
  ${EndIf}
  ${NSD_CreateLabel} 0 0 100% 18u "Uninstall removes ${PRODUCTNAME} from this folder."
  Pop $0
  ${NSD_CreateText} 0 17u 100% 14u "$INSTDIR"
  Pop $0
  SendMessage $0 ${EM_SETREADONLY} 1 0
  ${If} $Copies == "last"
    ${NSD_CreateCheckBox} 0 40u 100% 18u "Delete saved data, including loadouts, settings, and media"
    Pop $DataBox
  ${ElseIf} $Copies == "other"
    ${NSD_CreateLabel} 0 42u 100% 20u "Shared data and game files will stay available to the other edition."
    Pop $0
  ${ElseIf} $Copies == "same"
    ${NSD_CreateLabel} 0 42u 100% 24u "Another copy uses this edition's data and game files. They will stay."
    Pop $0
  ${Else}
    ${NSD_CreateLabel} 0 42u 100% 24u "Setup couldn't check for other copies. All saved data and game files will stay."
    Pop $0
  ${EndIf}
  ${If} $Copies == "last"
    ${NSD_CreateCheckBox} 0 63u 100% 18u "Remove managed built-ins from the game"
    Pop $GameBox
    ${NSD_CreateLabel} 0 111u 100% 26u "Your own mods, screenshots, and exports will stay."
    Pop $0
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function un.ReadOptions
  ${If} $DataBox != ""
    ${NSD_GetState} $DataBox $DataChoice
  ${EndIf}
  ${If} $GameBox != ""
    ${NSD_GetState} $GameBox $GameChoice
  ${EndIf}
FunctionEnd

Function un.ApplyOptions
  IfSilent done
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    Return
  ${EndIf}
  ${If} $GameChoice = 1
  ${OrIf} $DataChoice = 1
    StrCpy $R5 $Copies
    Call un.RunCleanup
    ${If} $R6 == "0"
    ${AndIf} $R7 == "unavailable"
      MessageBox MB_ICONEXCLAMATION|MB_OK "A game drive or network share was unavailable. Setup kept the cleanup records so a later uninstall can retry."
    ${ElseIf} $R6 != "0"
    ${OrIf} $R7 != "ok"
      MessageBox MB_ICONEXCLAMATION|MB_OK "Cleanup could not finish. Close both editions and the game, check your files, and run Uninstall again. Some selected files may already be gone."
      SetErrorLevel 2
      Abort
    ${EndIf}
  ${EndIf}
  done:
FunctionEnd
