; 安装器中文文案（SimpChinese）。
; 注意：配置了 customLanguageFiles 后，Tauri 会用本文件整体替换内置中文语言文件，
; 因此官方内置的 WebView2 / 应用运行拦截等键也必须在此补齐，否则对应页面文案为空。
; 单选框/复选框为单行控件，选项标题保持简短，模式差别与说明写进顶部 Label，避免换行叠压。

; ---- 安装范围页（MultiUser）----
LangString MULTIUSER_TEXT_INSTALLMODE_TITLE ${LANG_SIMPCHINESE} "安装范围"
LangString MULTIUSER_TEXT_INSTALLMODE_SUBTITLE ${LANG_SIMPCHINESE} "选择 Dockio 在这台电脑上的使用范围。"
LangString MULTIUSER_INNERTEXT_INSTALLMODE_TOP ${LANG_SIMPCHINESE} "全系统装入 Program Files，默认管理员常驻；当前用户装入本地 AppData，不做系统级改动。安装时均需管理员权限。"
LangString MULTIUSER_INNERTEXT_INSTALLMODE_ALLUSERS ${LANG_SIMPCHINESE} "为本机所有用户安装（全系统）"
LangString MULTIUSER_INNERTEXT_INSTALLMODE_CURRENTUSER ${LANG_SIMPCHINESE} "只为我自己安装"

; ---- 维护页：重装 / 卸载单选 ----
LangString alreadyInstalled ${LANG_SIMPCHINESE} "已安装"
LangString alreadyInstalledLong ${LANG_SIMPCHINESE} "检测到本机已安装 Dockio，可选择重新安装，或先卸载现有版本。"
LangString chooseMaintenanceOption ${LANG_SIMPCHINESE} "请选择维护方式"
LangString chooseHowToInstall ${LANG_SIMPCHINESE} "请选择安装方式"
LangString addOrReinstall ${LANG_SIMPCHINESE} "添加或重新安装"
LangString uninstallApp ${LANG_SIMPCHINESE} "卸载 Dockio"
LangString uninstallBeforeInstalling ${LANG_SIMPCHINESE} "先卸载现有版本再安装"
LangString dontUninstall ${LANG_SIMPCHINESE} "保留现有版本，继续安装"
LangString dontUninstallDowngrade ${LANG_SIMPCHINESE} "不卸载（降级已禁用）"
LangString olderOrUnknownVersionInstalled ${LANG_SIMPCHINESE} "检测到旧版本或无法识别的版本，建议先卸载再安装。"
LangString newerVersionInstalled ${LANG_SIMPCHINESE} "检测到更新的版本，降级安装需先卸载现有版本。"
LangString older ${LANG_SIMPCHINESE} "旧版本"
LangString unknown ${LANG_SIMPCHINESE} "未知版本"
LangString unableToUninstall ${LANG_SIMPCHINESE} "卸载现有版本失败，请手动卸载后重试。"

; ---- 卸载确认页：删除应用数据复选框 ----
LangString deleteAppData ${LANG_SIMPCHINESE} "同时删除应用数据与配置"

; ---- 完成页：桌面快捷方式复选框 ----
LangString createDesktop ${LANG_SIMPCHINESE} "在桌面创建快捷方式"

; ---- 降级拦截提示 ----
LangString silentDowngrades ${LANG_SIMPCHINESE} "不允许降级安装。"

; ---- 内置补齐：应用运行拦截 ----
LangString appRunning ${LANG_SIMPCHINESE} "${PRODUCTNAME} 正在运行！请关闭后再试。"
LangString noPermissionToCloseApp ${LANG_SIMPCHINESE} "权限不足，无法关闭 ${PRODUCTNAME}，请关闭后再试。"
LangString appRunningOkKill ${LANG_SIMPCHINESE} "${PRODUCTNAME} 正在运行！$\n点击确定以终止运行。"
LangString failedToKillApp ${LANG_SIMPCHINESE} "无法终止 ${PRODUCTNAME}。请关闭后再试。"

; ---- 内置补齐：WebView2 引导程序 ----
LangString installingWebview2 ${LANG_SIMPCHINESE} "正在安装 WebView2..."
LangString webview2Downloading ${LANG_SIMPCHINESE} "正在下载 WebView2 引导程序..."
LangString webview2DownloadSuccess ${LANG_SIMPCHINESE} "WebView2 引导程序下载成功"
LangString webview2DownloadError ${LANG_SIMPCHINESE} "错误：无法下载 WebView2 - $Webview2DownloadResult"
LangString webview2InstallSuccess ${LANG_SIMPCHINESE} "成功安装 WebView2"
LangString webview2InstallError ${LANG_SIMPCHINESE} "错误：安装 WebView2 时失败，错误代码：$Webview2InstallExitCode"
LangString webview2AbortError ${LANG_SIMPCHINESE} "无法安装 WebView2！没有它，此应用就无法运行。尝试重启安装程序。"
