!define PRODUCT_NAME "WebDavMount"
!define PRODUCT_VERSION "0.1.3"
; 桌面与开始菜单里显示的名字（程序本体仍叫 WebDavMount.exe）
!define SHORTCUT_NAME "WebDAV挂载盘"
!define DEFAULT_INSTDIR "D:\Program Files\WebDavMount"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MUI_ABORTWARNING
!define MUI_ICON "app.ico"
!define MUI_UNICON "app.ico"

Name "${PRODUCT_NAME}"
OutFile "WebDAV挂载盘_v0.1.3_Setup.exe"
InstallDir "${DEFAULT_INSTDIR}"
InstallDirRegKey HKCU "Software\WebDavMount" "InstallPath"
RequestExecutionLevel admin

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

; 卸载页里记住用户的选择：1 = 保留用户数据，0 = 完全清空
Var KeepData
; 卸载页两个色块的句柄。用独立变量而不是 $R0-$R9：MUI 的页面代码会覆盖 R 寄存器，
; 回调里读到旧值就会把颜色改到无效句柄上。
Var OptYes
Var OptNo
Var Hint
; WinFsp 检测用自定义变量（R 寄存器会被 MUI 页面覆盖，不能跨函数依赖）
Var WfDll
Var WfVerMS
Var WfRecent

; 卸载界面用自定义页替代系统确认框，这样"保留/清空"两个按钮的文案和配色都能自己定
UninstPage custom un.OptionsPage un.OptionsPageLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

Section "主程序文件"
    ; 程序本体与 winfsp-x64.dll 都放在安装根目录（普通路径），不再套 SxS\sxs.<标识>\bin。
    ; WinFsp 的 DLL 按自身路径判断是否带 SxS 后缀：路径里含 `\SxS\sxs.<标识>\` 才会去连
    ; SxS 驱动实例 `WinFsp+<标识>`；普通路径下走基础驱动服务 `WinFsp`（设备名无后缀）。
    ; 这样即使 SxS 驱动实例损坏/未注册，程序也能用系统基础驱动正常挂载。
    SetOutPath "$INSTDIR"
    File "WebDavMount.exe"
    File "WebDavMount.ico"
    File "winfsp-x64.dll"
    ; WinFsp 驱动运行时安装包：干净机器上检测不到已装 WinFsp 时，由下方流程静默安装它。
    ; 必须随包释放，否则未装 WinFsp 的电脑装上本程序也挂不上盘。
    File "WinFsp-x64.msi"

    ; 清理早期版本遗留的 SxS 子目录与根目录旧扁平文件，避免出现两份可执行文件
    Delete "$INSTDIR\WebDavClient.exe"
    Delete "$INSTDIR\winfsp-x64.sys"
    RMDir /r "$INSTDIR\SxS"
    CreateDirectory "$INSTDIR\Cache"

    ; 上次卸载若选择保留数据，这里把配置和缓存搬回安装目录
    ${GetParent} "$INSTDIR" $R2
    StrCpy $R3 "$R2\WebDavMount-用户数据"
    ${If} ${FileExists} "$R3\config.json"
        ${If} ${FileExists} "$INSTDIR\config.json"
            Delete "$INSTDIR\config.json"
        ${EndIf}
        Rename "$R3\config.json" "$INSTDIR\config.json"
    ${EndIf}
    ${If} ${FileExists} "$R3\secrets.bin"
        ${If} ${FileExists} "$INSTDIR\secrets.bin"
            Delete "$INSTDIR\secrets.bin"
        ${EndIf}
        Rename "$R3\secrets.bin" "$INSTDIR\secrets.bin"
    ${EndIf}
    ${If} ${FileExists} "$R3\settings.json"
        ${If} ${FileExists} "$INSTDIR\settings.json"
            Delete "$INSTDIR\settings.json"
        ${EndIf}
        Rename "$R3\settings.json" "$INSTDIR\settings.json"
    ${EndIf}
    ${If} ${FileExists} "$R3\Cache"
        RMDir "$INSTDIR\Cache"
        Rename "$R3\Cache" "$INSTDIR\Cache"
    ${EndIf}
    RMDir "$R3"

    ; ---- 检测已装 WinFsp：注册表 InstallDir 优先（兼容自定义安装目录），默认目录兜底 ----
    StrCpy $WfDll ""
    ; 32 位 NSIS 在 64 位系统读 HKLM\SOFTWARE 会被重定向到 WOW6432Node，两个键都试一遍
    ReadRegStr $R3 HKLM "SOFTWARE\WOW6432Node\WinFsp" "InstallDir"
    ${If} $R3 == ""
        ReadRegStr $R3 HKLM "SOFTWARE\WinFsp" "InstallDir"
    ${EndIf}
    ${If} ${FileExists} "$R3\winfsp-x64.dll"
        StrCpy $WfDll "$R3\winfsp-x64.dll"
    ${ElseIf} ${FileExists} "$R3\bin\winfsp-x64.dll"
        StrCpy $WfDll "$R3\bin\winfsp-x64.dll"
    ${EndIf}
    ${If} $WfDll == ""
        ${If} ${FileExists} "$PROGRAMFILES32\WinFsp\winfsp-x64.dll"
            StrCpy $WfDll "$PROGRAMFILES32\WinFsp\winfsp-x64.dll"
        ${ElseIf} ${FileExists} "$PROGRAMFILES32\WinFsp\bin\winfsp-x64.dll"
            StrCpy $WfDll "$PROGRAMFILES32\WinFsp\bin\winfsp-x64.dll"
        ${EndIf}
    ${EndIf}

    ; 已找到 dll：读版本，低于基线 2.2 视为过旧，仍走随包 msi 升级；读不到版本（损坏/非 dll）也按缺失处理
    ${If} $WfDll != ""
        GetDLLVersion "$WfDll" $WfVerMS $R4
        IfErrors WfNeedInstall
        Call WfIsRecent
        ${If} $WfRecent = 1
            DetailPrint "已检测到可用的 WinFsp，跳过随包驱动安装"
            Goto SkipWinFsp
        ${EndIf}
        DetailPrint "检测到旧版 WinFsp，将由随包安装包升级"
    ${EndIf}

WfNeedInstall:
    ${If} ${FileExists} "$INSTDIR\WinFsp-x64.msi"
        DetailPrint "正在安装/升级 WinFsp 运行时..."
        ExecWait 'msiexec /i "$INSTDIR\WinFsp-x64.msi" /passive /norestart' $R2
        DetailPrint "WinFsp 安装返回码: $R2"
        ; 0 = 成功；3010 = 成功但需要重启。其余返回码视为安装失败，明确提示用户手动装驱动，
        ; 避免静默失败后用户以为程序本身坏了、挂载时报看不懂的错误码。
        ${If} $R2 = 0
            DetailPrint "WinFsp 运行时安装成功"
        ${ElseIf} $R2 = 3010
            DetailPrint "WinFsp 运行时安装成功，建议重启电脑后再挂载"
        ${Else}
            MessageBox MB_ICONEXCLAMATION|MB_OK "WinFsp 驱动安装失败（返回码 $R2）。$\n$\n常见原因：旧版 WinFsp 仍在运行，或存在安装残留。$\n请先在「应用和功能」中卸载旧版 WinFsp、重启电脑后再重试；$\n也可手动安装本目录下的 WinFsp-x64.msi。"
        ${EndIf}
    ${Else}
        DetailPrint "未检测到 WinFsp，且安装包未附带 MSI，请手动安装 WinFsp"
    ${EndIf}

SkipWinFsp:
    CreateShortCut "$DESKTOP\${SHORTCUT_NAME}.lnk" "$INSTDIR\WebDavMount.exe" "" "$INSTDIR\WebDavMount.exe" 0
    CreateDirectory "$SMPROGRAMS\${PRODUCT_NAME}"
    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\${SHORTCUT_NAME}.lnk" "$INSTDIR\WebDavMount.exe" "" "$INSTDIR\WebDavMount.exe" 0
    WriteRegStr HKCU "Software\WebDavMount" "InstallPath" "$INSTDIR"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "DisplayName" "${PRODUCT_NAME}"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "DisplayVersion" "${PRODUCT_VERSION}"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount" "UninstallString" "$INSTDIR\uninstall.exe"
SectionEnd

Section "卸载程序"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    ; 开始菜单里放一个卸载入口，跟主程序图标放在一起
    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\卸载 ${SHORTCUT_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "Uninstall"
    ; 保留目录放在安装目录的同一层，不随 RMDir 一起删掉
    ${GetParent} "$INSTDIR" $R0
    StrCpy $R1 "$R0\WebDavMount-用户数据"

    ; 选择在卸载页面里完成；静默卸载不进页面，$KeepData 为空时按保留处理，避免脚本误删。
    ${If} $KeepData != "0"
        DetailPrint "保留用户配置和缓存到 $R1"
        CreateDirectory "$R1"
        IfFileExists "$INSTDIR\config.json" 0 +2
            Rename "$INSTDIR\config.json" "$R1\config.json"
        IfFileExists "$INSTDIR\secrets.bin" 0 +2
            Rename "$INSTDIR\secrets.bin" "$R1\secrets.bin"
        IfFileExists "$INSTDIR\settings.json" 0 +2
            Rename "$INSTDIR\settings.json" "$R1\settings.json"
        IfFileExists "$INSTDIR\Cache" 0 +2
            Rename "$INSTDIR\Cache" "$R1\Cache"
    ${Else}
        DetailPrint "已选择完全清空：删除配置、密码和缓存"
        RMDir /r "$R1"
    ${EndIf}

    Delete "$DESKTOP\${SHORTCUT_NAME}.lnk"
    Delete "$DESKTOP\${PRODUCT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\${SHORTCUT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\卸载 ${SHORTCUT_NAME}.lnk"
    RMDir "$SMPROGRAMS\${PRODUCT_NAME}"
    RMDir /r "$INSTDIR"
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount"
    DeleteRegKey HKCU "Software\WebDavMount"
SectionEnd

; ---------------- 卸载页：是（保留用户数据） / 否（完全清空） ----------------
; 两个选项做成整条色块，点击后原地压深一档，停一下再前进。
;   保留 = 浅蓝底 + 蓝字   #ECF5FF / #409EFF   按下 #C9E0FF / #1668C8
;   清空 = 珊瑚红底 + 白字 #F56C6C / #FFFFFF   按下 #D94A4A / #FFFFFF
; 三个坑：SetCtlColors 在本机 NSIS 3.13 按 0xRRGGBB 解析；
; 改色后界面线程在 Sleep 里不跑消息循环，重绘要自己来：WM_SETTEXT 触发失效 + WM_PAINT 立刻画；
; 句柄要放在自定义全局变量里，MUI 会覆盖 $R0-$R9。
!define OPT_BAR_STYLE "${DEFAULT_STYLES}|${WS_TABSTOP}|${SS_NOTIFY}|${SS_CENTER}|${SS_CENTERIMAGE}|${WS_BORDER}"

Function un.OptionsPage
    ${GetParent} "$INSTDIR" $R0
    StrCpy $R1 "$R0\WebDavMount-用户数据"

    !insertmacro MUI_HEADER_TEXT "卸载 WebDAV挂载盘" "请选择是否保留配置与缓存"

    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    CreateFont $8 "Microsoft YaHei UI" 10 400

    ${NSD_CreateLabel} 0 0 100% 36u "程序本体会被删除。挂载配置、已保存的密码和缓存可以保留到：$\r$\n$R1$\r$\n下次重新安装时会自动恢复。"
    Pop $1
    SendMessage $1 ${WM_SETFONT} $8 1

    nsDialogs::CreateControl "STATIC" "${OPT_BAR_STYLE}" 0 0 46u 143u 26u "是（保留用户数据）"
    Pop $2
    SendMessage $2 ${WM_SETFONT} $8 1
    SetCtlColors $2 0x409EFF 0xECF5FF
    StrCpy $OptYes $2

    nsDialogs::CreateControl "STATIC" "${OPT_BAR_STYLE}" 0 152u 46u 145u 26u "否（完全清空）"
    Pop $3
    SendMessage $3 ${WM_SETFONT} $8 1
    SetCtlColors $3 0xFFFFFF 0xF56C6C
    StrCpy $OptNo $3

    ${NSD_CreateLabel} 0 80u 100% 14u "点击任一选项即开始卸载；按 Esc 取消。"
    Pop $4
    StrCpy $Hint $4
    SendMessage $4 ${WM_SETFONT} $8 1

    ${NSD_OnClick} $2 un.KeepClick
    ${NSD_OnClick} $3 un.WipeClick

    nsDialogs::Show
FunctionEnd

Function un.OptionsPageLeave
    ; 直接按"继续"离开时 $KeepData 仍为空，卸载 Section 里按保留处理，不清数据
FunctionEnd

; 点完即时前进，不用再多按一次"继续"
Function un.KeepClick
    StrCpy $KeepData 1
    SetCtlColors $OptYes 0x1668C8 0xC9E0FF
    SendMessage $OptYes ${WM_SETTEXT} 0 "STR:是（保留用户数据）"
    SendMessage $OptYes ${WM_PAINT} 0 0
    Sleep 200
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${BM_CLICK} 0 0
FunctionEnd

Function un.WipeClick
    StrCpy $KeepData 0
    SetCtlColors $OptNo 0xFFFFFF 0xD94A4A
    SendMessage $OptNo ${WM_SETTEXT} 0 "STR:否（完全清空）"
    SendMessage $OptNo ${WM_PAINT} 0 0
    Sleep 200
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${BM_CLICK} 0 0
FunctionEnd

; 比较已装 WinFsp 与基线 2.2.0.0：$WfRecent=1 满足要求，0 过旧。
; 输入 $WfVerMS（GetDLLVersion 返回的高 DWORD，高字 major、低字 minor）
Function WfIsRecent
    Push $0
    Push $1
    IntOp $0 $WfVerMS >> 16
    IntOp $1 $WfVerMS & 0x0000FFFF
    ; major：=2 继续比 minor；>2 满足；<2 过旧
    IntCmp $0 2 WfCmpMinor WfRecent WfOld
WfCmpMinor:
    ; minor：>=2 满足；<2 过旧
    IntCmp $1 2 WfRecent WfRecent WfOld
WfRecent:
    StrCpy $WfRecent 1
    Goto WfIsRecentEnd
WfOld:
    StrCpy $WfRecent 0
WfIsRecentEnd:
    Pop $1
    Pop $0
FunctionEnd
