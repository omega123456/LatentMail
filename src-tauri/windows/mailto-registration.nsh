!define MAILTO_PROGID "LatentMail.mailto"
!define MAILTO_PROGID_KEY "Software\Classes\LatentMail.mailto"
!define MAILTO_APPLICATION_KEY "Software\LatentMail"
!define MAILTO_CAPABILITIES_KEY "Software\LatentMail\Capabilities"
!define REGISTERED_APPLICATIONS_KEY "Software\RegisteredApplications"

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${MAILTO_PROGID_KEY}" "" "${PRODUCTNAME} mailto link"
  WriteRegStr SHCTX "${MAILTO_PROGID_KEY}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "${MAILTO_PROGID_KEY}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "${MAILTO_CAPABILITIES_KEY}" "ApplicationName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${MAILTO_CAPABILITIES_KEY}" "ApplicationDescription" "${PRODUCTNAME} desktop Gmail client"
  WriteRegStr SHCTX "${MAILTO_CAPABILITIES_KEY}" "ApplicationIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
  WriteRegStr SHCTX "${MAILTO_CAPABILITIES_KEY}\URLAssociations" "mailto" "${MAILTO_PROGID}"
  WriteRegStr SHCTX "${REGISTERED_APPLICATIONS_KEY}" "${PRODUCTNAME}" "${MAILTO_CAPABILITIES_KEY}"
  !insertmacro UPDATEFILEASSOC
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue SHCTX "${REGISTERED_APPLICATIONS_KEY}" "${PRODUCTNAME}"
    DeleteRegKey SHCTX "${MAILTO_CAPABILITIES_KEY}"
    DeleteRegKey /ifempty SHCTX "${MAILTO_APPLICATION_KEY}"
    DeleteRegKey SHCTX "${MAILTO_PROGID_KEY}"
    !insertmacro UPDATEFILEASSOC
  ${EndIf}
!macroend
