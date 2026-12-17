!define PRODUCT_NAME "WebDavMount"
!define PRODUCT_VERSION "0.1.5"
; �����뿪ʼ�˵�����ʾ�����֣��������Խ� WebDavMount.exe��
!define SHORTCUT_NAME "WebDAV������"
!define DEFAULT_INSTDIR "D:\Program Files\WebDavMount"

!include "MUI2.nsh"
!include "FileFunc.nsh"
!define MUI_ABORTWARNING
!define MUI_ICON "app.ico"
!define MUI_UNICON "app.ico"

Name "${PRODUCT_NAME}"
OutFile "WebDAV������_v0.1.5_Setup.exe"
InstallDir "${DEFAULT_INSTDIR}"
InstallDirRegKey HKCU "Software\WebDavMount" "InstallPath"
RequestExecutionLevel admin

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

; ж��ҳ���ס�û���ѡ��? = �����û����ݣ�0 = ��ȫ���?Var KeepData
; ж��ҳ����ɫ��ľ�����ö������������� $R0-$R9��MUI ��ҳ�����Ḳ�� R �Ĵ�����
; �ص��������ֵ�ͻ����ɫ�ĵ���Ч����ϡ�?Var OptYes
Var OptNo
Var Hint
; WinFsp ������Զ��������R �Ĵ����ᱻ MUI ҳ�渲�ǣ����ܿ纯��������
Var WfDll
Var WfVerMS
Var WfRecent

; ж�ؽ������Զ���ҳ���ϵͳȷ�Ͽ�����?����/���?������ť���İ�����ɫ�����Լ���
UninstPage custom un.OptionsPage un.OptionsPageLeave
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

Section "�������ļ�"
    ; �������� winfsp-x64.dll �����ڰ�װ��Ŀ¼����ͨ·������������ SxS\sxs.<��ʶ>\bin��
    ; WinFsp �� DLL ������·���ж��Ƿ��?SxS ��׺��·���ﺬ `\SxS\sxs.<��ʶ>\` �Ż�ȥ��
    ; SxS ����ʵ�� `WinFsp+<��ʶ>`����ͨ·�����߻����������� `WinFsp`���豸���޺�׺����
    ; ������ʹ SxS ����ʵ����/δע�ᣬ����Ҳ����ϵͳ���������������ء�
    SetOutPath "$INSTDIR"
    File "WebDavMount.exe"
    File "WebDavMount.ico"
    File "winfsp-x64.dll"
    ; WinFsp ��������ʱ��װ�����ɾ������ϼ�ⲻ�����?WinFsp ʱ�����·����̾�Ĭ��װ����
    ; ��������ͷţ�����δ�?WinFsp �ĵ���װ�ϱ�����Ҳ�Ҳ����̡�
    File "WinFsp-x64.msi"

    ; �������ڰ汾������ SxS ��Ŀ¼���Ŀ¼�ɱ�ƽ�ļ�������������ݿ�ִ���ļ�
    Delete "$INSTDIR\WebDavClient.exe"
    Delete "$INSTDIR\winfsp-x64.sys"
    RMDir /r "$INSTDIR\SxS"
    CreateDirectory "$INSTDIR\Cache"

    ; �ϴ�ж����ѡ�������ݣ���������úͻ����ذ�װĿ�?    ${GetParent} "$INSTDIR" $R2
    StrCpy $R3 "$R2\WebDavMount-�û�����"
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

    ; ---- ������?WinFsp��ע���?InstallDir ���ȣ������Զ��尲װĿ¼����Ĭ��Ŀ¼���� ----
    StrCpy $WfDll ""
    ; 32 λ NSIS �� 64 λϵͳ�� HKLM\SOFTWARE �ᱻ�ض��� WOW6432Node������������һ��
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

    ; ���ҵ� dll�����汾�����ڻ��� 2.2 ��Ϊ���ɣ��������?msi �������������汾����/�� dll��Ҳ��ȱʧ����
    ${If} $WfDll != ""
        GetDLLVersion "$WfDll" $WfVerMS $R4
        IfErrors WfNeedInstall
        Call WfIsRecent
        ${If} $WfRecent = 1
            DetailPrint "�Ѽ�⵽���õ�?WinFsp����������������?
            Goto SkipWinFsp
        ${EndIf}
        DetailPrint "��⵽�ɰ�?WinFsp�����������װ������?
    ${EndIf}

WfNeedInstall:
    ${If} ${FileExists} "$INSTDIR\WinFsp-x64.msi"
        DetailPrint "���ڰ�װ/���� WinFsp ����ʱ..."
        ExecWait 'msiexec /i "$INSTDIR\WinFsp-x64.msi" /passive /norestart' $R2
        DetailPrint "WinFsp ��װ������: $R2"
        ; 0 = �ɹ���3010 = �ɹ�����Ҫ���������෵������Ϊ��װʧ�ܣ���ȷ��ʾ�û��ֶ�װ������
        ; ���⾲Ĭʧ�ܺ��û���Ϊ���������ˡ�����ʱ���������Ĵ����롣
        ${If} $R2 = 0
            DetailPrint "WinFsp ����ʱ��װ�ɹ�"
        ${ElseIf} $R2 = 3010
            DetailPrint "WinFsp ����ʱ��װ�ɹ��������������Ժ��ٹ���"
        ${Else}
            MessageBox MB_ICONEXCLAMATION|MB_OK "WinFsp ������װʧ�ܣ������� $R2����$\n$\n����ԭ�򣺾ɰ� WinFsp �������У�����ڰ�װ������?\n�����ڡ�Ӧ�ú͹��ܡ���ж�ؾɰ� WinFsp���������Ժ������ԣ�$\nҲ���ֶ���װ��Ŀ¼�µ� WinFsp-x64.msi��"
        ${EndIf}
    ${Else}
        DetailPrint "δ���?WinFsp���Ұ�װ��δ���� MSI�����ֶ���װ WinFsp"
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

Section "ж�س���"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    ; ��ʼ�˵����һ��ж����ڣ���������ͼ�����һ��?    CreateShortCut "$SMPROGRAMS\${PRODUCT_NAME}\ж�� ${SHORTCUT_NAME}.lnk" "$INSTDIR\uninstall.exe" "" "$INSTDIR\uninstall.exe" 0
SectionEnd

Section "Uninstall"
    ; ����Ŀ¼���ڰ�װĿ¼��ͬһ�㣬���� RMDir һ��ɾ��
    ${GetParent} "$INSTDIR" $R0
    StrCpy $R1 "$R0\WebDavMount-�û�����"

    ; ѡ����ж��ҳ������ɣ���Ĭж�ز���ҳ��?KeepData Ϊ��ʱ����������������ű���ɾ��?    ${If} $KeepData != "0"
        DetailPrint "�����û����úͻ��浽 $R1"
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
        DetailPrint "��ѡ����ȫ��գ�ɾ�����á�����ͻ���"
        RMDir /r "$R1"
    ${EndIf}

    Delete "$DESKTOP\${SHORTCUT_NAME}.lnk"
    Delete "$DESKTOP\${PRODUCT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\${SHORTCUT_NAME}.lnk"
    Delete "$SMPROGRAMS\${PRODUCT_NAME}\ж�� ${SHORTCUT_NAME}.lnk"
    RMDir "$SMPROGRAMS\${PRODUCT_NAME}"
    RMDir /r "$INSTDIR"
    DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\WebDavMount"
    DeleteRegKey HKCU "Software\WebDavMount"
SectionEnd

; ---------------- ж��ҳ���ǣ������û����ݣ� / ����ȫ��գ�?----------------
; ����ѡ����������ɫ�飬�����ԭ��ѹ��һ����ͣһ����ǰ����?;   ���� = ǳ���� + ����   #ECF5FF / #409EFF   ���� #C9E0FF / #1668C8
;   ���?= ɺ�����?+ ���� #F56C6C / #FFFFFF   ���� #D94A4A / #FFFFFF
; �����ӣ�SetCtlColors �ڱ��� NSIS 3.13 �� 0xRRGGBB ������
; ��ɫ������߳���?Sleep �ﲻ����Ϣѭ�����ػ�Ҫ�Լ�����WM_SETTEXT ����ʧЧ + WM_PAINT ���̻���
; ���Ҫ�����Զ���ȫ�ֱ����MUI �Ḳ�� $R0-$R9��
!define OPT_BAR_STYLE "${DEFAULT_STYLES}|${WS_TABSTOP}|${SS_NOTIFY}|${SS_CENTER}|${SS_CENTERIMAGE}|${WS_BORDER}"

Function un.OptionsPage
    ${GetParent} "$INSTDIR" $R0
    StrCpy $R1 "$R0\WebDavMount-�û�����"

    !insertmacro MUI_HEADER_TEXT "ж�� WebDAV������" "��ѡ���Ƿ��������뻺��"

    nsDialogs::Create 1018
    Pop $0
    ${If} $0 == error
        Abort
    ${EndIf}

    CreateFont $8 "Microsoft YaHei UI" 10 400

    ${NSD_CreateLabel} 0 0 100% 36u "������ᱻɾ�����������á��ѱ��������ͻ�����Ա�������$\r$\n$R1$\r$\n�´����°�װʱ���Զ��ָ���"
    Pop $1
    SendMessage $1 ${WM_SETFONT} $8 1

    nsDialogs::CreateControl "STATIC" "${OPT_BAR_STYLE}" 0 0 46u 143u 26u "�ǣ������û����ݣ�"
    Pop $2
    SendMessage $2 ${WM_SETFONT} $8 1
    SetCtlColors $2 0x409EFF 0xECF5FF
    StrCpy $OptYes $2

    nsDialogs::CreateControl "STATIC" "${OPT_BAR_STYLE}" 0 152u 46u 145u 26u "����ȫ��գ�?
    Pop $3
    SendMessage $3 ${WM_SETFONT} $8 1
    SetCtlColors $3 0xFFFFFF 0xF56C6C
    StrCpy $OptNo $3

    ${NSD_CreateLabel} 0 80u 100% 14u "�����һѡ���ʼж�أ���?Esc ȡ����"
    Pop $4
    StrCpy $Hint $4
    SendMessage $4 ${WM_SETFONT} $8 1

    ${NSD_OnClick} $2 un.KeepClick
    ${NSD_OnClick} $3 un.WipeClick

    nsDialogs::Show
FunctionEnd

Function un.OptionsPageLeave
    ; ֱ�Ӱ�"����"�뿪ʱ $KeepData ��Ϊ�գ�ж�� Section �ﰴ������������������
FunctionEnd

; ���꼴ʱǰ���������ٶఴһ��"����"
Function un.KeepClick
    StrCpy $KeepData 1
    SetCtlColors $OptYes 0x1668C8 0xC9E0FF
    SendMessage $OptYes ${WM_SETTEXT} 0 "STR:�ǣ������û����ݣ�"
    SendMessage $OptYes ${WM_PAINT} 0 0
    Sleep 200
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${BM_CLICK} 0 0
FunctionEnd

Function un.WipeClick
    StrCpy $KeepData 0
    SetCtlColors $OptNo 0xFFFFFF 0xD94A4A
    SendMessage $OptNo ${WM_SETTEXT} 0 "STR:����ȫ��գ�?
    SendMessage $OptNo ${WM_PAINT} 0 0
    Sleep 200
    GetDlgItem $0 $HWNDPARENT 1
    SendMessage $0 ${BM_CLICK} 0 0
FunctionEnd

; �Ƚ���װ WinFsp �����?2.2.0.0��$WfRecent=1 ����Ҫ��0 ���ɡ�
; ���� $WfVerMS��GetDLLVersion ���صĸ� DWORD������ major������ minor��
Function WfIsRecent
    Push $0
    Push $1
    IntOp $0 $WfVerMS >> 16
    IntOp $1 $WfVerMS & 0x0000FFFF
    ; major��=2 ������ minor��>2 ���㣻<2 ����
    IntCmp $0 2 WfCmpMinor WfRecent WfOld
WfCmpMinor:
    ; minor��>=2 ���㣻<2 ����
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
