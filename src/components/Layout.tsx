import { Outlet } from "react-router-dom";
import { MergeReceipt } from "./MergeReceipt";
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";
import { WindowFrame } from "./WindowFrame";

export function Layout() {
  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        {/* 内距由 .app-main 一处给（宽窗 20/28，窄窗分两档收窄）：utility 层的
            px-7 会盖掉媒体查询，所以这里不带内距 class。 */}
        <main className="app-main flex-1 overflow-y-auto">
          {/* 重复启动被合并时在这里留一句交代：跨页生效，不占位。 */}
          <MergeReceipt />
          <Outlet />
        </main>
      </div>
      <WindowFrame />
    </div>
  );
}
