; English installer strings (English).
; With customLanguageFiles configured, Tauri replaces the built-in English language
; file wholesale, so the built-in WebView2 / app-running strings must be defined here
; as well; otherwise those pages render an empty caption.
; Radio buttons and checkboxes are single-line controls: keep captions short and put
; explanations in the top label to avoid wrapped text overlapping the next control.

; ---- Install scope page (MultiUser) ----
LangString MULTIUSER_TEXT_INSTALLMODE_TITLE ${LANG_ENGLISH} "Installation Scope"
LangString MULTIUSER_TEXT_INSTALLMODE_SUBTITLE ${LANG_ENGLISH} "Choose who can use Dockio on this computer."
LangString MULTIUSER_INNERTEXT_INSTALLMODE_TOP ${LANG_ENGLISH} "System-wide installs to Program Files and runs elevated by default; per-user installs to your local AppData with no system changes. The installer needs administrator rights either way."
LangString MULTIUSER_INNERTEXT_INSTALLMODE_ALLUSERS ${LANG_ENGLISH} "Install for all users"
LangString MULTIUSER_INNERTEXT_INSTALLMODE_CURRENTUSER ${LANG_ENGLISH} "Install just for me"

; ---- Maintenance page: reinstall / uninstall radios ----
LangString alreadyInstalled ${LANG_ENGLISH} "Already Installed"
LangString alreadyInstalledLong ${LANG_ENGLISH} "Dockio is already installed. You can reinstall it, or uninstall the existing version first."
LangString chooseMaintenanceOption ${LANG_ENGLISH} "Choose a maintenance option"
LangString chooseHowToInstall ${LANG_ENGLISH} "Choose how to install"
LangString addOrReinstall ${LANG_ENGLISH} "Add or reinstall"
LangString uninstallApp ${LANG_ENGLISH} "Uninstall Dockio"
LangString uninstallBeforeInstalling ${LANG_ENGLISH} "Uninstall before installing"
LangString dontUninstall ${LANG_ENGLISH} "Keep existing version and continue"
LangString dontUninstallDowngrade ${LANG_ENGLISH} "Do not uninstall (downgrade disabled)"
LangString olderOrUnknownVersionInstalled ${LANG_ENGLISH} "An older or unknown version was detected. Uninstall it before installing."
LangString newerVersionInstalled ${LANG_ENGLISH} "A newer version was detected. Uninstall it before downgrading."
LangString older ${LANG_ENGLISH} "older"
LangString unknown ${LANG_ENGLISH} "unknown"
LangString unableToUninstall ${LANG_ENGLISH} "Failed to uninstall the existing version. Please uninstall manually and retry."

; ---- Uninstall confirm page: delete app data checkbox ----
LangString deleteAppData ${LANG_ENGLISH} "Also delete app data and settings"

; ---- Finish page: desktop shortcut checkbox ----
LangString createDesktop ${LANG_ENGLISH} "Create a desktop shortcut"

; ---- Downgrade block message ----
LangString silentDowngrades ${LANG_ENGLISH} "Downgrade installation is not allowed."

; ---- Built-in fallback: app running / close prompt ----
LangString appRunning ${LANG_ENGLISH} "${PRODUCTNAME} is running! Please close it first then try again."
LangString noPermissionToCloseApp ${LANG_ENGLISH} "Insufficient permissions to close ${PRODUCTNAME}, please close it and try again"
LangString appRunningOkKill ${LANG_ENGLISH} "${PRODUCTNAME} is running!$\nClick OK to kill it"
LangString failedToKillApp ${LANG_ENGLISH} "Failed to kill ${PRODUCTNAME}. Please close it first then try again"

; ---- Built-in fallback: WebView2 bootstrapper ----
LangString installingWebview2 ${LANG_ENGLISH} "Installing WebView2..."
LangString webview2Downloading ${LANG_ENGLISH} "Downloading WebView2 bootstrapper..."
LangString webview2DownloadSuccess ${LANG_ENGLISH} "WebView2 bootstrapper downloaded successfully"
LangString webview2DownloadError ${LANG_ENGLISH} "Error: Downloading WebView2 Failed - $Webview2DownloadResult"
LangString webview2InstallSuccess ${LANG_ENGLISH} "WebView2 installed successfully"
LangString webview2InstallError ${LANG_ENGLISH} "Error: Installing WebView2 failed with exit code $Webview2InstallExitCode"
LangString webview2AbortError ${LANG_ENGLISH} "Failed to install WebView2! The app can't run without it. Try restarting the installer."
