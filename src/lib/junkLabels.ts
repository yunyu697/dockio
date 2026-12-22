/**
 * 系统占用那 15 项的名字与「删了会怎样」。
 *
 * 清单本身（哪些 id、什么档、能不能删）由后端 `system_junk_items` 给，这里只放
 * 措辞：该用什么口气劝人、用哪种语言说，是界面的事。规则页与计划页的「清理范围
 * / 排除项」、系统占用页的表格都从这里取同一份文案，避免同一项在两处叫两个名字。
 */
export const JUNK_LABEL: Record<string, string> = {
  wer_user: "sysJunkWerUser",
  wer_system: "sysJunkWerSystem",
  delivery_opt: "sysJunkDelivery",
  update_cache: "sysJunkUpdateCache",
  system_temp: "sysJunkSystemTemp",
  cbs_logs: "sysJunkCbsLogs",
  dism_logs: "sysJunkDismLogs",
  live_kernel: "sysJunkLiveKernel",
  crash_dumps: "sysJunkDumps",
  memory_dump: "sysJunkMemoryDump",
  windows_old: "sysJunkWinOld",
  prefetch: "sysJunkPrefetch",
  hibernate: "sysJunkHibernate",
  swapfile: "sysJunkSwapfile",
  pagefile: "sysJunkPagefile",
  pagefile2: "sysJunkPagefile2",
};

export const JUNK_HINT: Record<string, string> = {
  wer_user: "sysJunkWerHint",
  wer_system: "sysJunkWerHint",
  delivery_opt: "sysJunkDeliveryHint",
  update_cache: "sysJunkUpdateHint",
  system_temp: "sysJunkSystemTempHint",
  cbs_logs: "sysJunkCbsLogsHint",
  dism_logs: "sysJunkDismLogsHint",
  live_kernel: "sysJunkLiveKernelHint",
  crash_dumps: "sysJunkDumpsHint",
  memory_dump: "sysJunkMemoryDumpHint",
  windows_old: "sysJunkWinOldHint",
  prefetch: "sysJunkPrefetchHint",
  hibernate: "sysJunkHibernateHint",
  swapfile: "sysJunkSwapfileHint",
  pagefile: "sysJunkPagefileHint",
  pagefile2: "sysJunkPagefileHint",
};

/** 风险档的颜色：安全=中性、谨慎=提醒色、只报=次要。危险色留给「正在删」。 */
export const JUNK_RISK_COLOR: Record<string, string> = {
  safe: "text-secondary",
  careful: "text-warning",
  report: "text-tertiary",
};
