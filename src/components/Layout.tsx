import { Outlet } from "react-router-dom";
import { Sidebar } from "./Sidebar";
import { TopBar } from "./TopBar";
import { WindowFrame } from "./WindowFrame";

export function Layout() {
  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <TopBar />
        <main className="flex-1 overflow-y-auto px-7 py-5">
          <Outlet />
        </main>
      </div>
      <WindowFrame />
    </div>
  );
}
