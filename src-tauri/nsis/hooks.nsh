; Dockio NSIS 钩子（X5）：把风扇控制服务绑进安装/卸载链。
;
; 为什么要挂钩子而不是让用户进界面点一次：
;   · 安装器本来就要管理员权限，这里装服务不额外弹 UAC；
;   · 卸载时若不清服务，会留下一个没人管的常驻提权进程——那是最不能留的东西。
;
; 侧车在安装目录下的固定位置来自 tauri.conf.json 的 bundle.resources 映射：
;   "../sidecar/dist/Dockio.Sensors.exe" -> "sidecars/Dockio.Sensors.exe"

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Installing Dockio sensor service..."
  ExecWait '"$INSTDIR\sidecars\Dockio.Sensors.exe" --install-service' $0
  DetailPrint "Dockio sensor service install exit: $0"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "Removing Dockio sensor service..."
  ExecWait '"$INSTDIR\sidecars\Dockio.Sensors.exe" --uninstall-service' $0
  DetailPrint "Dockio sensor service uninstall exit: $0"
!macroend