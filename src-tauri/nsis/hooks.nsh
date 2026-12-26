; Dockio NSIS 钩子（X5 / Z1）：把风扇控制服务绑进安装/卸载/升级链。
;
; 为什么要挂钩子而不是让用户进界面点一次：
;   · 安装器本来就要管理员权限，这里装服务不额外弹 UAC；
;   · 卸载时若不清服务，会留下一个没人管的常驻提权进程——那是最不能留的东西。
;
; 侧车在安装目录下的固定位置来自 tauri.conf.json 的 bundle.resources 映射：
;   "../sidecar/dist/Dockio.Sensors.exe" -> "sidecars/Dockio.Sensors.exe"

; 升级时文件复制发生在 POSTINSTALL 之前：先停服务，否则运行中的进程锁着 exe，
; 复制要么失败、要么留下「新文件在盘上、旧进程还在跑」的假升级（批 Z / Z1）。
; 首次安装时服务不存在（sc 回 1060），这条什么也不做。
!macro NSIS_HOOK_PREINSTALL
  DetailPrint "Stopping Dockio sensor service before upgrade..."
  ExecWait '"$SYSDIR\sc.exe" stop Dockio.Sensors' $0
  DetailPrint "Dockio sensor service stop exit: $0"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Installing Dockio sensor service..."
  ; --install-service 自身也会 stop → 等真停 → start：装完必定跑到新二进制。
  ExecWait '"$INSTDIR\sidecars\Dockio.Sensors.exe" --install-service' $0
  DetailPrint "Dockio sensor service install exit: $0"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DetailPrint "Removing Dockio sensor service..."
  ExecWait '"$INSTDIR\sidecars\Dockio.Sensors.exe" --uninstall-service' $0
  DetailPrint "Dockio sensor service uninstall exit: $0"
!macroend