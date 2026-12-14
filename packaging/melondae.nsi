Unicode true
ManifestDPIAware true
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 8

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"

!ifndef PRODUCT_ID
  !define PRODUCT_ID "Melondae"
!endif
!define REG_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT_ID}"

Name "Melon~dae"
OutFile "${PACKAGE_EXE}"
InstallDir "$LOCALAPPDATA\Programs\${PRODUCT_ID}"
InstallDirRegKey HKCU "${REG_KEY}" "InstallLocation"
VIProductVersion "${WINDOWS_VERSION}"
VIAddVersionKey /LANG=1033 "ProductName" "Melon~dae"
VIAddVersionKey /LANG=1033 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "FileDescription" "Melon~dae setup"
VIAddVersionKey /LANG=1033 "LegalCopyright" "Melon~dae"

!define MUI_ICON "${PRODUCT_ICON}"
!define MUI_UNICON "${PRODUCT_ICON}"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "English"

LangString AppFiles ${LANG_SPANISH} "Melon~dae y herramientas de video"
LangString AppFiles ${LANG_ENGLISH} "Melon~dae and video tools"
LangString StartShortcut ${LANG_SPANISH} "Acceso directo en el menú Inicio"
LangString StartShortcut ${LANG_ENGLISH} "Start menu shortcut"
LangString SystemRequired ${LANG_SPANISH} "Este instalador requiere Windows 10 o posterior de 64 bits."
LangString SystemRequired ${LANG_ENGLISH} "This installer requires 64-bit Windows 10 or later."

Function .onInit
  SetRegView 64
  SetShellVarContext current
  ${IfNot} ${IsNativeAMD64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(SystemRequired)" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Section "$(AppFiles)"
  SectionIn RO
  !include "${INSTALL_PAYLOAD}"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${REG_KEY}" "DisplayName" "Melon~dae"
  WriteRegStr HKCU "${REG_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${REG_KEY}" "DisplayIcon" "$INSTDIR\melondae.exe"
  WriteRegStr HKCU "${REG_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REG_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${REG_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REG_KEY}" "NoRepair" 1
SectionEnd

Section /o "$(StartShortcut)"
  CreateDirectory "$SMPROGRAMS\${PRODUCT_ID}"
  CreateShortcut "$SMPROGRAMS\${PRODUCT_ID}\Melon~dae.lnk" "$INSTDIR\melondae.exe"
SectionEnd

Section "Uninstall"
  SetRegView 64
  SetShellVarContext current
  !include "${REMOVE_PAYLOAD}"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\${PRODUCT_ID}\Melon~dae.lnk"
  RMDir "$SMPROGRAMS\${PRODUCT_ID}"
  DeleteRegKey HKCU "${REG_KEY}"
  RMDir "$INSTDIR"
SectionEnd
