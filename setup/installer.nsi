!define PRODUCT_NAME "WebDavMount"
!define PRODUCT_VERSION "0.1.1"
; 桌面与开始菜单里显示的名字（程序本体仍叫 WebDavMount.exe）
!define SHORTCUT_NAME "WebDAV挂载盘"
!define DEFAULT_INSTDIR "D:\Program Files\WebDavMount"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MUI_ABORTWARNING
!define MUI_ICON "app.ico"
!define MUI_UNICON "app.ico"

Name "${PRODUCT_NAME}"
OutFile "WebDavMountSetup.exe"
InstallDir "${DEFAULT_INSTDIR}"
InstallDirRegKey HKCU "Software\WebDavMount" "InstallPath"
RequestExecutionLevel admin

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"

Section "主程序文件"
    ; WinFsp 2.x 采用 SxS（并存版本）机制：只有当程序和 winfsp-x64.dll
    ; 位于 SxS\sxs.<标识>\bin 目录下时，DLL 才能解析出正确的设备名，
    ; 否则创建文件系统会返回 0xD0000035（STATUS_OBJECT_NAME_COLLISION）。
    ; 这里按注册表里当前生效的 SxS 标识镜像同样的目录结构。
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\WinFsp" "SxsDir"
    StrCpy $0 $0 -1                 ; 去掉末尾反斜杠
    ${GetFileName} "$0" $R0         ; 取最后一段，即 sxs.<标识>
    ${If} $R0 == ""
        StrCpy $R0 "sxs.local"
    ${EndIf}
    StrCpy $R1 "$INSTDIR\SxS\$R0\bin"

    SetOutPath "$R1"
    File "WebDavMount.exe"
    File "WebDavMount.ico"
    File "winfsp-x64.dll"

    SetOutPath "$INSTDIR"
    ; 清理早期版本遗留在安装根目录的扁平文件，避免出现两份可执行文件
    Delete "$INSTDIR\WebDavMount.exe"
    Delete "$INSTDIR\WebDavClient.exe"
    Delete "$INSTDIR\winfsp-x64.dll"
    Delete "$INSTDIR\winfsp-x64.sys"
    CreateDirectory "$INSTDIR\Cache"
    WriteRegStr HKCU "Software\WebDavMount" "SxSDir" "$R1"

    ; 检测 WinFsp 运行时；缺失时尝试随包安装
    IfFileExists "$PROGRAMFILES32\WinFsp\bin\winfsp-x64.dll" SkipWinFsp
    IfFileExists "$INSTDIR\WinFsp-x64.msi" DoInstallWinFsp
    DetailPrint "未检测到 WinFsp，且安装包未附带 MSI，请手动安装 WinFsp"
    Goto SkipWinFsp

DoInstallWinFsp:
    DetailPrint "正在安装 WinFsp 运行时..."
    ExecWait 'msiexec /i "$INSTDIR\WinFsp-x64.msi" /passive /norestart' $R2
    DetailPrint "WinFsp 安装返回码: $R2"

SkipWinFsp:
    CreateShortCut "$DESKTOP\${SHORTCUT_NAME}.lnk" "$R1\WebDavMount.exe" "" "$R1\WebDavMount.exe" 0
    CreateDirectory "$SMPROGRAMS\${PRODUCT_NAME}"
    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\${SHORTCUT_NAME}.lnk" "$R1\WebDavMount.exe" "" "$R1\WebDavMount.exe" 0
    WriteRegStr HKCU "Software\WebDavMount" "InstallPath" "$INSTDIR"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "DisplayName" "${PRODUCT_NAME}"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "DisplayVersion" "${PRODUCT_VERSION}"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "UninstallString" "$INSTDIR\uninstall.exe"
SectionEnd

Section "卸载程序"
    WriteUninstaller "$INSTDIR\uninstall.exe"
SectionEnd

Section "Uninstall"
    Delete "$DESKTOP\${SHORTCUT_NAME}.lnk"
    Delete "$DESKTOP\${PRODUCT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\${SHORTCUT_NAME}.lnk"
    RMDir "$SMPROGRAMS\${PRODUCT_NAME}"
    RMDir /r "$INSTDIR"
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount"
    DeleteRegKey HKCU "Software\WebDavMount"
SectionEnd
