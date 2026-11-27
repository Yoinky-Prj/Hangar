; Helpers for installer.nsi, copied from Tauri's NSIS template (tauri-bundler
; 2.10.6, crates/tauri-bundler/src/bundle/windows/nsis/utils.nsh; MIT or
; Apache-2.0, Copyright 2019-2024 Tauri Programme within The Commons
; Conservancy). Changes: CheckIfAppIsRunning takes its messages from plain
; LangStrings instead of nsis_tauri_utils::StrReplace, so stock NSIS is enough.

; Per-user install: shell folders and HKCU of the current user, 64-bit registry view.
!macro SetContext
  SetShellVarContext current
  ${If} ${RunningX64}
    SetRegView 64
  ${EndIf}
!macroend

!define /ifndef ERROR_MORE_DATA 234

; Asks Restart Manager which processes use `executablePath` and closes them:
; silently with /S or /P, after an OK/Cancel prompt otherwise. During an
; in-app update the running hangar.exe has been renamed to hangar.exe.old, so
; nothing uses hangar.exe and the running copy is left alone.
!macro CheckIfAppIsRunning executablePath
  !define UniqueID ${__LINE__}

  !insertmacro RestartManager_StartSession $R0
  ${If} $R0 != ""
    !insertmacro RestartManager_RegisterFile $R0 "${executablePath}"
    ${If} $0 = 0
      System::Call 'RSTRTMGR::RmGetList(p R0, *i .r1, *i .r2, p 0, *i .r3) i .r0'
      ; ERROR_SUCCESS means no running processes, ERROR_MORE_DATA means there are some
      ${If} $0 = ${ERROR_MORE_DATA}
        StrCpy $R1 "$(appRunning)"
        StrCpy $R3 "$(failedToKillApp)"
        ; No permission to shut it down (it runs elevated, say): ask the user to close it.
        IntOp $0 $3 & ${RmRebootReasonPermissionDenied}
        ${If} $0 <> 0
          StrCpy $R1 "$(noPermissionToCloseApp)"
          StrCpy $R3 $R1
          Goto kill_failed_${UniqueID}
        ${EndIf}
        IfSilent kill_${UniqueID} 0
        ${IfThen} $PassiveMode != 1 ${|} MessageBox MB_OKCANCEL "$(appRunningOkKill)" IDOK kill_${UniqueID} IDCANCEL cancel_${UniqueID} ${|}
        kill_${UniqueID}:
          System::Call 'RSTRTMGR::RmShutdown(p R0, i ${RmForceShutdown}, p 0) i .r0'
          ${If} $0 = 0
            Goto app_check_done_${UniqueID}
          ${EndIf}
        kill_failed_${UniqueID}:
          IfSilent silent_${UniqueID} ui_${UniqueID}
          silent_${UniqueID}:
            System::Call 'kernel32::AttachConsole(i -1)i.r0'
            ${If} $0 != 0
              System::Call 'kernel32::GetStdHandle(i -11)i.r0'
              System::call 'kernel32::SetConsoleTextAttribute(i r0, i 0x0004)' ; red
              FileWrite $0 "$R1$\n"
            ${EndIf}
            !insertmacro RestartManager_EndSession $R0
            Abort
          ui_${UniqueID}:
            !insertmacro RestartManager_EndSession $R0
            Abort $R3
        cancel_${UniqueID}:
          !insertmacro RestartManager_EndSession $R0
          Abort $R1
        app_check_done_${UniqueID}:
      ${EndIf}
    ${EndIf}
    !insertmacro RestartManager_EndSession $R0
  ${EndIf}

  !undef UniqueID
!macroend

; Gives a shortcut the app's AppUserModelID, so a window of the running app
; (which sets the same ID) groups with it on the taskbar.
!macro SetLnkAppUserModelId shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call 'Oleaut32::SysAllocString(w "${BUNDLEID}") i.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'

        System::Call 'Oleaut32::SysFreeString($3)'
        System::Free $4
        System::Free $5
        ${IPropertyStore::Commit} $2 ""
        ${IUnknown::Release} $2 ""
        ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; Deletes the app's jump list entries and recent destinations.
!macro DeleteAppUserModelId
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_DestinationList} ${IID_ICustomDestinationList} r1 ""
  ${If} $1 P<> 0
    ${ICustomDestinationList::DeleteList} $1 '("${BUNDLEID}")'
    ${IUnknown::Release} $1 ""
  ${EndIf}
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ApplicationDestinations} ${IID_IApplicationDestinations} r1 ""
  ${If} $1 P<> 0
    ${IApplicationDestinations::SetAppID} $1 '("${BUNDLEID}")i.r0'
    ${If} $0 >= 0
      ${IApplicationDestinations::RemoveAllDestinations} $1 ''
    ${EndIf}
    ${IUnknown::Release} $1 ""
  ${EndIf}
!macroend

; Unpins a shortcut from Start and the taskbar.
; From https://stackoverflow.com/a/42816728/16993372
!macro UnpinShortcut shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_StartMenuPin} ${IID_IStartMenuPinnedList} r0 ""
  ${If} $0 P<> 0
      System::Call 'SHELL32::SHCreateItemFromParsingName(ws, p0, g "${IID_IShellItem}", *p0r1)' "${shortcut}"
      ${If} $1 P<> 0
          ${IStartMenuPinnedList::RemoveFromList} $0 '(r1)'
          ${IUnknown::Release} $1 ""
      ${EndIf}
      ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

!define /ifndef MAX_PATH 260
!define /ifndef SLGP_RAWPATH 0x4

; Pushes 1 if the .lnk `shortcut` points at `target`, else 0.
; Modifies $0, $1, $2, $3.
!macro IsShortcutTarget shortcut target
  StrCpy $3 0
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}", .r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READ})'
      System::Alloc MAX_PATH
      Pop $2
      ${IShellLink::GetPath} $0 '(.r2, ${MAX_PATH}, 0, ${SLGP_RAWPATH})'
      ${If} $2 == "${target}"
        StrCpy $3 1
      ${EndIf}
      System::Free $2
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  Push $3
!macroend

; Removes the WebView2 profile the Tauri version kept in
; %LOCALAPPDATA%\<identifier>\EBWebView (caches only: Hangar's web UI stored
; nothing in the browser), then that folder if it is now empty. A running
; WebView2 holds EBWebView\lockfile open without delete sharing: while it can't
; be deleted the profile is in use (the Tauri version is still running, as it
; is during an in-app update) and is left whole rather than half deleted; the
; Slint app removes it when it next starts. Outside update mode it waits up to
; 5 s, since WebView2's processes outlive a Hangar that Restart Manager just
; closed by a moment. `un` is "" for the installer and "un." for the uninstaller.
!macro DefineRemoveWebView2Data un
  Function ${un}RemoveWebView2Data
    StrCpy $R8 "$LOCALAPPDATA\${BUNDLEID}"
    StrCpy $R9 0
    ${IfNot} ${FileExists} "$R8\EBWebView\*.*"
      Return
    ${EndIf}
    retry:
      Delete "$R8\EBWebView\lockfile"
      ${If} ${FileExists} "$R8\EBWebView\lockfile"
        IntOp $R9 $R9 + 1
        ${If} $UpdateMode <> 1
        ${AndIf} $R9 < 10
          Sleep 500
          Goto retry
        ${EndIf}
        DetailPrint "WebView2 data is in use; ${PRODUCTNAME} removes it when it next starts."
        Return
      ${EndIf}
    DetailPrint "Removing the WebView2 data the previous version left: $R8\EBWebView"
    RMDir /r "$R8\EBWebView"
    RMDir "$R8"
  FunctionEnd
!macroend
