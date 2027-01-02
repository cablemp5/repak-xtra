; repakxtra: Tauri CLI 2.9.5's own NSIS template (build.ps1 checks the CLI version still matches), with its changes
; marked '; repakxtra:'. The pages are license, install, and finish. The default folder is %LOCALAPPDATA%\Programs\<app>.
; Nothing is ever killed by name (repakxtra.exe can be another copy elsewhere): only this folder's exe is checked.
; Shared storage cleanup requires an interactive choice and a second check for other copies.
Unicode true
ManifestDPIAware true
; Add in `dpiAwareness` `PerMonitorV2` to manifest for Windows 10 1607+ (note this should not affect lower versions since they should be able to ignore this and pick up `dpiAware` `true` set by `ManifestDPIAware true`)
; Currently undocumented on NSIS's website but is in the Docs folder of source tree, see
; https://github.com/kichik/nsis/blob/5fc0b87b819a9eec006df4967d08e522ddd651c9/Docs/src/attributes.but#L286-L300
; https://github.com/tauri-apps/tauri/pull/10106
ManifestDPIAwareness PerMonitorV2

!if "{{compression}}" == "none"
  SetCompress off
!else
  ; Set the compression algorithm. We default to LZMA.
  SetCompressor /SOLID "{{compression}}"
!endif

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include "utils.nsh"
!include "FileAssociation.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"

; repakxtra: whether this folder's exe is running (a running exe cannot be opened for writing). The template's own check
; kills every process of this user with the exe's name, which would close another copy (a zip copy, a test build). Asks
; to close it and retry. A silent run stops instead (exit code 2), and the app's updater puts the previous version back
!macro RepakxtraCheckAppClosed
  ; A custom /D= can put two editions over the same resources and uninstall.exe.
  FindFirst $R8 $R9 "$INSTDIR\repakx*.exe"
  ${While} $R9 != ""
    ; Windows also matches 8.3 names: the updater's .repakxtra-installing-*.exe placeholder is REPAKX~1.EXE
    StrCpy $R7 $R9 6
    ${If} $R7 == "repakx"
    ${AndIf} $R9 != "${MAINBINARYNAME}.exe"
      FindClose $R8
      MessageBox MB_ICONEXCLAMATION|MB_YESNO "$R9 is in the folder ${PRODUCTNAME} uses:$\r$\n$INSTDIR$\r$\n$\r$\n${PRODUCTNAME} needs a folder of its own. Move $R9 to another folder, or delete it if you don't use it, then try again.$\r$\n$\r$\nOpen the folder now?" /SD IDNO IDNO +2
        ExecShell "open" "$INSTDIR"
      SetErrorLevel 2
      Abort
    ${EndIf}
    FindNext $R8 $R9
  ${EndWhile}
  FindClose $R8
  ClearErrors
  !define RepakxtraID ${__LINE__}
  ${If} ${FileExists} "$INSTDIR\${MAINBINARYNAME}.exe"
    retry_${RepakxtraID}:
    ClearErrors
    FileOpen $R9 "$INSTDIR\${MAINBINARYNAME}.exe" a
    ${If} ${Errors}
      IfSilent 0 +2
        Abort
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Windows won't let ${MAINBINARYNAME}.exe be changed in this folder:$\r$\n$INSTDIR$\r$\n$\r$\nClose ${PRODUCTNAME}, then click Retry. If it isn't open, restart your PC and try again." IDRETRY retry_${RepakxtraID}
      Abort
    ${EndIf}
    FileClose $R9
  ${EndIf}
  !undef RepakxtraID
  ; last, once the folder is this edition's and the app is closed. Any other exit than 3 (PowerShell blocked) goes on as
  ; setups before it did
  !define RepakxtraFree ${__LINE__}
  InitPluginsDir
  File "/oname=$PLUGINSDIR\free-folder.ps1" "${FreeFolderSource}"
  retry_free_${RepakxtraFree}:
  nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$PLUGINSDIR\free-folder.ps1" -Install "$INSTDIR" -App "${MAINBINARYNAME}"'
  Pop $R8
  Pop $R9
  ${If} $R8 == 3
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Windows won't let setup change this file:$\r$\n$INSTDIR\$R9$\r$\nClose ${PRODUCTNAME} and anything using that file, then click Retry. If it keeps happening, restart your PC and try again." /SD IDCANCEL IDRETRY retry_free_${RepakxtraFree}
    SetErrorLevel 2
    Abort
  ${EndIf}
  !undef RepakxtraFree
!macroend

; repakxtra: stops the install when a file it wrote is gone. Retry looks again, after the user restores it
!macro RepakxtraCheckFile file
  ${IfNot} ${FileExists} "$INSTDIR\${file}"
    StrCpy $R9 "${file}"
    Call FileMissing
  ${EndIf}
!macroend

!define WEBVIEW2APPGUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

!define MANUFACTURER "{{manufacturer}}"
!define PRODUCTNAME "{{product_name}}"
!define VERSION "{{version}}"
!define VERSIONWITHBUILD "{{version_with_build}}"
!define HOMEPAGE "{{homepage}}"
!define INSTALLMODE "{{install_mode}}"
!define LICENSE "{{license}}"
!define INSTALLERICON "{{installer_icon}}"
!define SIDEBARIMAGE "{{sidebar_image}}"
!define MAINBINARYNAME "{{main_binary_name}}"
!define MAINBINARYSRCPATH "{{main_binary_path}}"
!define BUNDLEID "{{bundle_id}}"
!define COPYRIGHT "{{copyright}}"
!define OUTFILE "{{out_file}}"
!define ARCH "{{arch}}"
!define ADDITIONALPLUGINSPATH "{{additional_plugins_path}}"
!define ALLOWDOWNGRADES "{{allow_downgrades}}"
!define DISPLAYLANGUAGESELECTOR "{{display_language_selector}}"
!define INSTALLWEBVIEW2MODE "{{install_webview2_mode}}"
!define WEBVIEW2INSTALLERARGS "{{webview2_installer_args}}"
!define WEBVIEW2BOOTSTRAPPERPATH "{{webview2_bootstrapper_path}}"
!define WEBVIEW2INSTALLERPATH "{{webview2_installer_path}}"
!define MINIMUMWEBVIEW2VERSION "{{minimum_webview2_version}}"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"
!define UNINSTALLERSIGNCOMMAND "{{uninstaller_sign_cmd}}"
!define ESTIMATEDSIZE "{{estimated_size}}"
!define STARTMENUFOLDER "{{start_menu_folder}}"

Var PassiveMode
Var UpdateMode
Var NoShortcutMode
Var OldMainBinaryName

Name "${PRODUCTNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"

; We don't actually use this value as default install path,
; it's just for nsis to append the product name folder in the directory selector
; https://nsis.sourceforge.io/Reference/InstallDir
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

# additional plugins
!addplugindir "${ADDITIONALPLUGINSPATH}"

; Uninstaller signing command
!if "${UNINSTALLERSIGNCOMMAND}" != ""
  !uninstfinalize '${UNINSTALLERSIGNCOMMAND}'
!endif

; Handle install mode, `perUser`, `perMachine` or `both`
!if "${INSTALLMODE}" == "perMachine"
  RequestExecutionLevel admin
!endif

!if "${INSTALLMODE}" == "currentUser"
  RequestExecutionLevel user
!endif

!if "${INSTALLMODE}" == "both"
  !define MULTIUSER_MUI
  !define MULTIUSER_INSTALLMODE_INSTDIR "${PRODUCTNAME}"
  !define MULTIUSER_INSTALLMODE_COMMANDLINE
  !if "${ARCH}" == "x64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !else if "${ARCH}" == "arm64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !endif
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${UNINSTKEY}"
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "CurrentUser"
  !define MULTIUSER_INSTALLMODEPAGE_SHOWUSERNAME
  !define MULTIUSER_INSTALLMODE_FUNCTION RestorePreviousInstallLocation
  !define MULTIUSER_EXECUTIONLEVEL Highest
  !include MultiUser.nsh
!endif

; repakxtra: a file that cannot be written offers Retry or Cancel, never Ignore: skipping one leaves old and new files mixed
AllowSkipFiles off
FileErrorText "" "Setup can't write this file:$\r$\n$0$\r$\n$\r$\nClose ${PRODUCTNAME}, then click Retry. If that doesn't help, restart your PC and run setup again."

; Installer icon
!if "${INSTALLERICON}" != ""
  !define MUI_ICON "${INSTALLERICON}"
!endif

; Installer sidebar image
!if "${SIDEBARIMAGE}" != ""
  !define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDEBARIMAGE}"
!endif

; repakxtra: no header image, the page header is its title and subtitle only (the sidebar image stays on the finish page)

; Define registry key to store installer language
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${MANUPRODUCTKEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"

; Installer pages, must be ordered as they appear
; 1. Welcome Page
; repakxtra: never shown, the license page comes first
!define MUI_PAGE_CUSTOMFUNCTION_PRE Skip
!insertmacro MUI_PAGE_WELCOME

; 2. License Page (if defined)
!if "${LICENSE}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  ; repakxtra: accept or decline as two choices, Next works only on accept. The texts wrap in their labels (no hard breaks)
  !define MUI_PAGE_HEADER_TEXT "License agreement"
  !define MUI_PAGE_HEADER_SUBTEXT "Read the terms before you install ${PRODUCTNAME}."
  !define MUI_LICENSEPAGE_TEXT_TOP "Scroll down or press Page Down to read the whole agreement."
  !define MUI_LICENSEPAGE_TEXT_BOTTOM "To install ${PRODUCTNAME}, accept the agreement."
  !define MUI_LICENSEPAGE_RADIOBUTTONS
  !define MUI_LICENSEPAGE_RADIOBUTTONS_TEXT_ACCEPT "I &accept the agreement"
  !define MUI_LICENSEPAGE_RADIOBUTTONS_TEXT_DECLINE "I &do not accept the agreement"
  !insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!endif

; 3. Install mode (if it is set to `both`)
!if "${INSTALLMODE}" == "both"
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !insertmacro MULTIUSER_PAGE_INSTALLMODE
!endif

; 4. Choose install directory page
; repakxtra: never shown, a per-user app goes where Windows puts them (/D= still sets it)
!define MUI_PAGE_CUSTOMFUNCTION_PRE Skip
!insertmacro MUI_PAGE_DIRECTORY

; 5. Start menu shortcut page
Var AppStartMenuFolder
!if "${STARTMENUFOLDER}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !define MUI_STARTMENUPAGE_DEFAULTFOLDER "${STARTMENUFOLDER}"
!else
  !define MUI_PAGE_CUSTOMFUNCTION_PRE Skip
!endif
!insertmacro MUI_PAGE_STARTMENU Application $AppStartMenuFolder

; 6. Installation page
; repakxtra: it moves on to the finish page by itself (SetAutoClose in Section Install), a failed install stays on its log
!insertmacro MUI_PAGE_INSTFILES

; 7. Finish page
; Keeps MUI from closing the uninstaller's page too
!define MUI_FINISHPAGE_NOAUTOCLOSE
; repakxtra: two choices, both on: open the app, and a desktop shortcut (the same <product>.lnk the app's setup step
; counts, xtra_shortcut.rs). A passive or silent run never shows this page, so its Install section makes the shortcut
!define MUI_FINISHPAGE_TITLE "${PRODUCTNAME} is ready"
!define MUI_FINISHPAGE_TEXT "Setup installed ${PRODUCTNAME} on this PC. Choose what happens when you click Finish."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Open ${PRODUCTNAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION FinishDesktopShortcut
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FinishShow
!insertmacro MUI_PAGE_FINISH

; repakxtra: /UPDATE or /NS makes no desktop shortcut, so the box shows unticked and greyed
Function FinishShow
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    ${NSD_Uncheck} $mui.FinishPage.ShowReadme
    EnableWindow $mui.FinishPage.ShowReadme 0
  ${EndIf}
FunctionEnd

; repakxtra: Finish runs Open before the shortcut checkbox, so Open makes a ticked shortcut first: the app's setup step
; must already see it when the window loads
Var DesktopShortcutDone
Function RunMainBinary
  ${NSD_GetState} $mui.FinishPage.ShowReadme $0
  ${If} $0 == ${BST_CHECKED}
    Call FinishDesktopShortcut
  ${EndIf}
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
FunctionEnd

; repakxtra: the finish page's checkbox asked for it. As stock CreateOrUpdateDesktopShortcut does, nothing happens in an
; update (/UPDATE) or with /NS (the finish page unticks and greys the box then,
; FinishShow): an old link's move to the new exe is RetargetOldDesktopShortcut's job in the Install section. Otherwise an
; existing <product>.lnk is kept as it is (its arguments, icon, and hotkey are the user's): only its target moves to this
; exe when it points elsewhere. A new one is made only when none exists
Function FinishDesktopShortcut
  ${If} $DesktopShortcutDone = 1
    Return
  ${EndIf}
  StrCpy $DesktopShortcutDone 1
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}
  ${If} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 0
      !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    ${EndIf}
    Return
  ${EndIf}
  CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
FunctionEnd

; Uninstaller Pages
!include "{{installer_hooks}}"
UninstPage custom un.Options un.ReadOptions

; 2. Uninstalling Page
!insertmacro MUI_UNPAGE_INSTFILES

;Languages
{{#each languages}}
!insertmacro MUI_LANGUAGE "{{this}}"
{{/each}}
!insertmacro MUI_RESERVEFILE_LANGDLL
{{#each language_files}}
  !include "{{this}}"
{{/each}}

Function .onInit
  ; A silent update must match the running app before setup touches files or Installed apps.
  ${GetOptions} $CMDLINE "/EDITIONEXE=" $R1
  ${IfNot} ${Errors}
  ${AndIf} $R1 != "${MAINBINARYNAME}.exe"
    SetErrorLevel 1
    Abort
  ${EndIf}
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/NS" $NoShortcutMode
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  !if "${DISPLAYLANGUAGESELECTOR}" == "true"
    !insertmacro MUI_LANGDLL_DISPLAY
  !endif

  !insertmacro SetContext

  ${If} $INSTDIR == "${PLACEHOLDER_INSTALL_DIR}"
    ; Set default install location
    !if "${INSTALLMODE}" == "perMachine"
      ${If} ${RunningX64}
        !if "${ARCH}" == "x64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else if "${ARCH}" == "arm64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else
          StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
        !endif
      ${Else}
        StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
      ${EndIf}
    !else if "${INSTALLMODE}" == "currentUser"
      StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${PRODUCTNAME}" ; repakxtra: where Windows puts per-user apps
    !endif

    Call RestorePreviousInstallLocation
  ${EndIf}


  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_INIT
  !endif
FunctionEnd


Section EarlyChecks
  ; Abort silent installer if downgrades is disabled
  !if "${ALLOWDOWNGRADES}" == "false"
  ${If} ${Silent}
    ; If downgrading
    ${If} $R0 = -1
      System::Call 'kernel32::AttachConsole(i -1)i.r0'
      ${If} $0 <> 0
        System::Call 'kernel32::GetStdHandle(i -11)i.r0'
        System::call 'kernel32::SetConsoleTextAttribute(i r0, i 0x0004)' ; set red color
        FileWrite $0 "$(silentDowngrades)"
      ${EndIf}
      Abort
    ${EndIf}
  ${EndIf}
  !endif

SectionEnd

Section WebView2
  ; Check if Webview2 is already installed and skip this section
  ${If} ${RunningX64}
    ReadRegStr $4 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${Else}
    ReadRegStr $4 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${EndIf}
  ${If} $4 == ""
    ReadRegStr $4 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2APPGUID}" "pv"
  ${EndIf}

  ${If} $4 == ""
    ; Webview2 installation
    ;
    ; Skip if updating
    ${If} $UpdateMode <> 1
      get_webview2:
      !if "${INSTALLWEBVIEW2MODE}" == "downloadBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        DetailPrint "$(webview2Downloading)"
        NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Pop $0
        ${If} $0 == "success"
          DetailPrint "$(webview2DownloadSuccess)"
        ${Else}
          DetailPrint "$(webview2DownloadError)"
          Goto webview2_failed
        ${EndIf}
        StrCpy $6 "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Goto install_webview2
      !endif

      !if "${INSTALLWEBVIEW2MODE}" == "embedBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebview2Setup.exe" "${WEBVIEW2BOOTSTRAPPERPATH}"
        DetailPrint "$(installingWebview2)"
        StrCpy $6 "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Goto install_webview2
      !endif

      !if "${INSTALLWEBVIEW2MODE}" == "offlineInstaller"
        Delete "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe" "${WEBVIEW2INSTALLERPATH}"
        DetailPrint "$(installingWebview2)"
        StrCpy $6 "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
        Goto install_webview2
      !endif

      Goto webview2_done

      install_webview2:
        DetailPrint "$(installingWebview2)"
        ; $6 holds the path to the webview2 installer
        ClearErrors
        ExecWait '"$6" ${WEBVIEW2INSTALLERARGS} /install' $1
        IfErrors webview2_failed
        ${If} $1 = 0
          DetailPrint "$(webview2InstallSuccess)"
          Goto webview2_done
        ${EndIf}
        DetailPrint "$(webview2InstallError)"
      ; repakxtra: says what to do. Cancel offers the same Microsoft installer through the browser
      webview2_failed:
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${PRODUCTNAME} needs Microsoft WebView2, and setup couldn't install it.$\r$\n$\r$\nCheck your internet connection, then click Retry." /SD IDCANCEL IDRETRY get_webview2
        MessageBox MB_YESNO|MB_ICONQUESTION "Download WebView2 from Microsoft in your browser instead?$\r$\n$\r$\nOpen the file it downloads, then run this setup again." /SD IDNO IDNO +2
          ExecShell "open" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
        SetErrorLevel 2
        Abort "$(webview2AbortError)"
      webview2_done:
    ${EndIf}
  ${Else}
    !if "${MINIMUMWEBVIEW2VERSION}" != ""
      ${VersionCompare} "${MINIMUMWEBVIEW2VERSION}" "$4" $R0
      ${If} $R0 = 1
        update_webview:
          DetailPrint "$(installingWebview2)"
          ${If} ${RunningX64}
            ReadRegStr $R1 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate" "path"
          ${Else}
            ReadRegStr $R1 HKLM "SOFTWARE\Microsoft\EdgeUpdate" "path"
          ${EndIf}
          ${If} $R1 == ""
            ReadRegStr $R1 HKCU "SOFTWARE\Microsoft\EdgeUpdate" "path"
          ${EndIf}
          ${If} $R1 != ""
            ; Chromium updater docs: https://source.chromium.org/chromium/chromium/src/+/main:docs/updater/user_manual.md
            ; Modified from "HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\Microsoft EdgeWebView\ModifyPath"
            ExecWait `"$R1" /install appguid=${WEBVIEW2APPGUID}&needsadmin=true` $1
            ${If} $1 = 0
              DetailPrint "$(webview2InstallSuccess)"
            ${Else}
              MessageBox MB_ICONEXCLAMATION|MB_ABORTRETRYIGNORE "$(webview2InstallError)" IDIGNORE ignore IDRETRY update_webview
              Quit
              ignore:
            ${EndIf}
          ${EndIf}
      ${EndIf}
    !endif
  ${EndIf}
SectionEnd

Section Install
  SetOutPath $INSTDIR

  !ifmacrodef NSIS_HOOK_PREINSTALL
    !insertmacro NSIS_HOOK_PREINSTALL
  !endif

  !insertmacro RepakxtraCheckAppClosed ; repakxtra: this folder's exe only, never killed

  ; Copy resources
  {{#each resources_dirs}}
    CreateDirectory "$INSTDIR\\{{this}}"
  {{/each}}
  {{#each resources}}
    File /a "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}

  ; Copy external binaries
  {{#each binaries}}
    File /a "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}

  ; Keep a launchable exe throughout extraction. The old copy can recover an interrupted update.
  ; One fixed name, so a retry or the uninstaller removes what an interrupted run left.
  StrCpy $R8 "$INSTDIR\${MAINBINARYNAME}.exe.partial"
  ClearErrors
  Delete "$R8"
  IfErrors main_exe_failed
  File "/oname=$R8" "${MAINBINARYSRCPATH}"
  IfErrors main_exe_failed
  System::Call 'kernel32::MoveFileExW(w r18, w "$INSTDIR\${MAINBINARYNAME}.exe", i 9) i .r0'
  IntCmp $0 0 main_exe_failed main_exe_ready main_exe_ready
  main_exe_failed:
    Delete "$R8"
    SetErrorLevel 1
    Abort "Setup could not replace ${MAINBINARYNAME}.exe. Close the app and run setup again."
  main_exe_ready:

  ; Create file associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
       !insertmacro APP_ASSOCIATE "{{ext}}" "{{or association.name ext}}" "{{association-description association.description ext}}" "$INSTDIR\${MAINBINARYNAME}.exe,0" "Open with ${PRODUCTNAME}" "$INSTDIR\${MAINBINARYNAME}.exe $\"%1$\""
    {{/each}}
  {{/each}}

  ; Save a displaced portable or test copy before setup takes its callback.
  ReadRegStr $R7 SHCTX "Software\Classes\${MAINBINARYNAME}\shell\open\command" ""
  StrCpy $R8 $R7 -6 1
  ${If} $R7 == "$\"$R8$\" $\"%1$\""
  ${AndIf} $R8 != "$INSTDIR\${MAINBINARYNAME}.exe"
    ReadRegStr $R9 SHCTX "Software\${MAINBINARYNAME}\PortableCopies" "$R8"
    ${If} $R9 == ""
      WriteRegStr SHCTX "Software\${MAINBINARYNAME}\PortableCopies" "$R8" "$R8"
    ${EndIf}
  ${EndIf}
  WriteRegStr SHCTX "Software\Classes\${MAINBINARYNAME}" "URL Protocol" ""
  WriteRegStr SHCTX "Software\Classes\${MAINBINARYNAME}" "" "URL:${MAINBINARYNAME} Protocol"
  WriteRegStr SHCTX "Software\Classes\${MAINBINARYNAME}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "Software\Classes\${MAINBINARYNAME}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""

  ; Create uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Save $INSTDIR in registry for future installations
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR

  !if "${INSTALLMODE}" == "both"
    ; Save install mode to be selected by default for the next installation such as updating
    ; or when uninstalling
    WriteRegStr SHCTX "${UNINSTKEY}" $MultiUser.InstallMode 1
  !endif

  ; Remove old main binary if it doesn't match new main binary name
  ReadRegStr $OldMainBinaryName SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}

  ; Save current MAINBINARYNAME for future updates
  WriteRegStr SHCTX "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"

  ; Registry information for add/remove programs
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoRepair" "1"

  ${GetSize} "$INSTDIR" "/M=uninstall.exe /S=0K /G=0" $0 $1 $2
  IntOp $0 $0 + ${ESTIMATEDSIZE}
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "$0"

  !if "${HOMEPAGE}" != ""
    WriteRegStr SHCTX "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "URLUpdateInfo" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "HelpLink" "${HOMEPAGE}"
  !endif

  ; repakxtra: an antivirus can take a file right after it is written, so setup never says ready without looking
  !insertmacro RepakxtraCheckFile "${MAINBINARYNAME}.exe"
  {{#each resources}}
    !insertmacro RepakxtraCheckFile "{{this.[1]}}"
  {{/each}}

  ; Create start menu shortcut
  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    Call CreateOrUpdateStartMenuShortcut
  !insertmacro MUI_STARTMENU_WRITE_END

  ; repakxtra: a passive or silent run never shows the finish page and its shortcut checkbox, so it makes the desktop
  ; shortcut here (it skips itself for /NS and /UPDATE)
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call CreateOrUpdateDesktopShortcut
  ${Else}
    ; an interactive run makes it from the finish page's checkbox, but a shortcut to the old exe name still moves to
    ; the new one whatever that box says (CreateOrUpdateDesktopShortcut's first step)
    Call RetargetOldDesktopShortcut
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTINSTALL
    !insertmacro NSIS_HOOK_POSTINSTALL
  !endif

  SetAutoClose true
SectionEnd

Function .onInstSuccess
  ; Check for `/R` flag only in silent and passive installers because
  ; GUI installer has a toggle for the user to (re)start the app
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetOptions} $CMDLINE "/R" $R0
    ${IfNot} ${Errors}
      ${GetOptions} $CMDLINE "/ARGS" $R0
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "$R0"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro SetContext

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_UNINIT
  !endif

  !insertmacro MUI_UNGETLANGUAGE

  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}
FunctionEnd

!macro RemoveOwnedProtocol scheme
  ReadRegStr $R7 SHCTX "Software\Classes\${scheme}\shell\open\command" ""
  ${If} $R7 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
    ${If} $R8 != ""
    ${AndIf} ${FileExists} "$R8"
      WriteRegStr SHCTX "Software\Classes\${scheme}\DefaultIcon" "" "$\"$R8$\",0"
      WriteRegStr SHCTX "Software\Classes\${scheme}\shell\open\command" "" "$\"$R8$\" $\"%1$\""
    ${Else}
      DeleteRegKey SHCTX "Software\Classes\${scheme}"
    ${EndIf}
  ${EndIf}
!macroend

Section Uninstall

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif

  !insertmacro RepakxtraCheckAppClosed ; repakxtra: this folder's exe only, never killed
  Call un.ApplyOptions

  Delete "$INSTDIR\${MAINBINARYNAME}.exe"
  Delete "$INSTDIR\${MAINBINARYNAME}.exe.repakxtra-part"
  Delete "$INSTDIR\${MAINBINARYNAME}.exe.partial" ; repakxtra: what an interrupted install left

  ; Delete resources
  {{#each resources}}
    Delete "$INSTDIR\\{{this.[1]}}"
    Delete "$INSTDIR\\{{this.[1]}}.repakxtra-part"
  {{/each}}

  ; Delete external binaries
  {{#each binaries}}
    Delete "$INSTDIR\\{{this}}"
    Delete "$INSTDIR\\{{this}}.repakxtra-part"
  {{/each}}

  ; Keep exported logs and anything the user saved here. A junction may lead outside this copy.
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\Logs") i.r0'
  IntOp $0 $0 & 0x400
  ${If} $0 = 0
  ${AndIf} $UpdateMode <> 1
  ${AndIfNot} ${Silent}
    Delete "$INSTDIR\Logs\startup.log"
    Delete "$INSTDIR\Logs\repakx.log"
    Delete "$INSTDIR\Logs\repakx.old.log"
    RMDir "$INSTDIR\Logs"
  ${EndIf}

  ; Delete app associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
      !insertmacro APP_UNASSOCIATE "{{ext}}" "{{or association.name ext}}"
    {{/each}}
  {{/each}}

  ${If} $UpdateMode <> 1
    ; A running copy reclaims its scheme, so the last setup to run need not own it.
    StrCpy $R8 ""
    !if "${PRODUCTNAME}" == "${MAINBINARYNAME}"
      StrCpy $R6 "${MAINBINARYNAME} test"
    !else
      StrCpy $R6 "${MAINBINARYNAME}"
    !endif
    ReadRegStr $R7 SHCTX "${MANUKEY}\$R6" ""
    ReadRegStr $R9 SHCTX "Software\Microsoft\Windows\CurrentVersion\Uninstall\$R6" "InstallLocation"
    ${If} $R7 != ""
    ${AndIf} $R9 == "$\"$R7$\""
    ${AndIf} ${FileExists} "$R7\${MAINBINARYNAME}.exe"
      StrCpy $R8 "$R7\${MAINBINARYNAME}.exe"
    ${EndIf}
    StrCpy $R6 0
    ${Do}
      EnumRegValue $R7 SHCTX "Software\${MAINBINARYNAME}\PortableCopies" $R6
      ${If} $R7 == ""
        ${ExitDo}
      ${EndIf}
      ${If} ${FileExists} "$R7"
        ${GetFileName} "$R7" $R9
        ReadRegStr $R5 SHCTX "Software\${MAINBINARYNAME}\PortableCopies" "$R7"
        ${If} $R8 == ""
          ${If} $R9 == "${MAINBINARYNAME}.exe"
          ${OrIf} $R5 == "${MAINBINARYNAME}"
            StrCpy $R8 $R7
          ${Else}
            ; Only a legacy renamed portable needs an edition check.
            InitPluginsDir
            File "/oname=$PLUGINSDIR\uninstall.ps1" "${CleanupSource}"
            nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$PLUGINSDIR\uninstall.ps1" -App "${MAINBINARYNAME}" -Product "${PRODUCTNAME}" -Install "$INSTDIR" -Mode Handler -Candidate "$R7"'
            Pop $R5
            Pop $R9
            ${If} $R5 == "0"
            ${AndIf} $R9 == "match"
              StrCpy $R8 $R7
            ${EndIf}
          ${EndIf}
        ${EndIf}
        IntOp $R6 $R6 + 1
      ${Else}
        ; Prune only the uninstalled copy or a file missing on its original volume.
        ${If} $R7 != "$INSTDIR\${MAINBINARYNAME}.exe"
          ${GetRoot} "$R7" $R9
          ${IfNot} ${FileExists} "$R9\*.*"
            IntOp $R6 $R6 + 1
            ${Continue}
          ${EndIf}
          ReadRegStr $R5 SHCTX "Software\${MAINBINARYNAME}\PortableCopies\Volumes" "$R7"
          ${If} $R5 == ""
            ${GetRoot} "$WINDIR" $R4
          ${Else}
            System::Call 'kernel32::GetVolumePathNameW(w R7, w .R9, i ${NSIS_MAX_STRLEN}) i.R3'
            ${If} $R3 == 1
              System::Call 'kernel32::GetVolumeNameForVolumeMountPointW(w R9, w .R4, i ${NSIS_MAX_STRLEN}) i.R3'
            ${EndIf}
            StrLen $R2 $R9
            ${If} $R3 != 1
              StrCpy $R4 ""
            ${ElseIf} $R2 > 3
              StrCpy $R4 "$R4|$R9"
            ${EndIf}
            StrCpy $R9 $R5
          ${EndIf}
          ${If} $R9 != $R4
            IntOp $R6 $R6 + 1
            ${Continue}
          ${EndIf}
        ${EndIf}
        DeleteRegValue SHCTX "Software\${MAINBINARYNAME}\PortableCopies\Volumes" "$R7"
        ClearErrors
        DeleteRegValue SHCTX "Software\${MAINBINARYNAME}\PortableCopies" "$R7"
        ${If} ${Errors}
          ${ExitDo}
        ${EndIf}
      ${EndIf}
    ${Loop}
    DeleteRegKey /ifempty SHCTX "Software\${MAINBINARYNAME}\PortableCopies\Volumes"
    DeleteRegKey /ifempty SHCTX "Software\${MAINBINARYNAME}\PortableCopies"
    DeleteRegKey /ifempty SHCTX "Software\${MAINBINARYNAME}"
    !insertmacro RemoveOwnedProtocol "${MAINBINARYNAME}"
  ${EndIf}


  ; Delete uninstaller
  Delete "$INSTDIR\uninstall.exe"

  {{#each resources_ancestors}}
  RMDir /REBOOTOK "$INSTDIR\\{{this}}"
  {{/each}}
  RMDir "$INSTDIR"

  ; Remove shortcuts if not updating
  ${If} $UpdateMode <> 1
    ${If} $Copies == "last"
      !insertmacro DeleteAppUserModelId
    ${EndIf}

    ; Remove start menu shortcut
    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
    !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${EndIf}
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}

    ; Remove desktop shortcuts
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
    !if "${PRODUCTNAME}" == "${MAINBINARYNAME} test"
      !insertmacro IsShortcutTarget "$DESKTOP\${MAINBINARYNAME}test.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
      Pop $0
      ${If} $0 = 1
        !insertmacro UnpinShortcut "$DESKTOP\${MAINBINARYNAME}test.lnk"
        Delete "$DESKTOP\${MAINBINARYNAME}test.lnk"
      ${EndIf}
    !endif
  ${EndIf}

  ; repakxtra: an old uninstaller must not unregister a newer copy elsewhere.
  ReadRegStr $R7 SHCTX "${UNINSTKEY}" "UninstallString"
  ${If} $R7 == "$\"$INSTDIR\uninstall.exe$\""
    DeleteRegKey SHCTX "${UNINSTKEY}"
  ${EndIf}
  ${If} $UpdateMode <> 1
    ReadRegStr $R7 SHCTX "${MANUPRODUCTKEY}" ""
    ${If} $R7 == "$INSTDIR"
      DeleteRegValue SHCTX "${MANUPRODUCTKEY}" ""
      DeleteRegValue SHCTX "${MANUPRODUCTKEY}" "Installer Language"
      DeleteRegKey /ifempty SHCTX "${MANUPRODUCTKEY}"
      DeleteRegKey /ifempty SHCTX "${MANUKEY}"
    ${EndIf}
    ReadRegStr $R7 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    ${If} $R7 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
    ${OrIf} $R7 == "$INSTDIR\${MAINBINARYNAME}.exe"
      DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
    ${EndIf}
  ${EndIf}



  !ifmacrodef NSIS_HOOK_POSTUNINSTALL
    !insertmacro NSIS_HOOK_POSTUNINSTALL
  !endif

  ; Auto close if passive mode or updating
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

; repakxtra: $R9 is the missing file's path inside $INSTDIR
Function FileMissing
  ${DoUntil} ${FileExists} "$INSTDIR\$R9"
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "This file disappeared right after setup wrote it:$\r$\n$INSTDIR\$R9$\r$\n$\r$\nAn antivirus most likely removed it. Open Windows Security > Virus & threat protection > Protection history, pick the file, choose Actions > Restore, then click Retry. If you use another antivirus, restore it there." /SD IDCANCEL IDRETRY +3
      SetErrorLevel 2
      Abort "Setup stopped because $R9 is missing."
  ${Loop}
FunctionEnd

Function RestorePreviousInstallLocation
  ReadRegStr $4 SHCTX "${MANUPRODUCTKEY}" ""
  StrCmp $4 "" +2 0
    StrCpy $INSTDIR $4
FunctionEnd

Function Skip
  Abort
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd

Function CreateOrUpdateStartMenuShortcut
  ; We used to use product name as MAINBINARYNAME
  ; migrate old shortcuts to target the new MAINBINARYNAME
  StrCpy $R0 0

  !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $R0 1
  ${EndIf}

  !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    StrCpy $R0 1
  ${EndIf}

  ${If} $R0 = 1
    Return
  ${EndIf}

  ; Skip creating shortcut if in update mode or no shortcut mode
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}

  !if "${STARTMENUFOLDER}" != ""
    CreateDirectory "$SMPROGRAMS\$AppStartMenuFolder"
    CreateShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
  !else
    CreateShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "$SMPROGRAMS\${PRODUCTNAME}.lnk"
  !endif
FunctionEnd

; repakxtra: CreateOrUpdateDesktopShortcut's migration step on its own, for an interactive install (Section Install)
Function RetargetOldDesktopShortcut
  !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  ${EndIf}
FunctionEnd

Function CreateOrUpdateDesktopShortcut
  ; We used to use product name as MAINBINARYNAME
  ; migrate old shortcuts to target the new MAINBINARYNAME
  !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\$OldMainBinaryName"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Return
  ${EndIf}

  ; Skip creating shortcut if in update mode or no shortcut mode
  ${If} $UpdateMode = 1
  ${OrIf} $NoShortcutMode = 1
    Return
  ${EndIf}

  CreateShortcut "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro SetLnkAppUserModelId "$DESKTOP\${PRODUCTNAME}.lnk"
FunctionEnd
