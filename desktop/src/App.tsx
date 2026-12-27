import { useEffect } from "react";

import { Home } from "./components/Home";
import { SettingsSheet } from "./components/SettingsSheet";
import { TitleBar } from "./components/TitleBar";
import { ToolboxSheet } from "./components/ToolboxSheet";
import { useStore } from "./lib/store";
import logo from "../src-tauri/icons/128x128.png";

export default function App() {
  const bootstrap = useStore((s) => s.bootstrap);
  const booted = useStore((s) => s.booted);
  const panel = useStore((s) => s.panel);
  const setPanel = useStore((s) => s.setPanel);
  const consoleEmbedded = useStore((s) => s.consoleEmbedded);
  const start = useStore((s) => s.start);
  const stop = useStore((s) => s.stop);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  return (
    <div className="flex h-full flex-col overflow-hidden bg-bg text-fg">
      <TitleBar />
      <main className="relative min-h-0 flex-1">
        {/* 内嵌控制台是同一窗口里的第二个 webview，会盖住这里的内容区。 */}
        {!consoleEmbedded && (booted ? <Home /> : <Splash />)}
        {panel === "settings" && <SettingsSheet onClose={() => void setPanel("none")} />}
        {panel === "toolbox" && (
          <ToolboxSheet
            onClose={() => void setPanel("none")}
            onRepair={() => {
              void setPanel("none");
              void (async () => {
                if (useStore.getState().snapshot.phase !== "idle") await stop();
                await start(true);
              })();
            }}
          />
        )}
      </main>
    </div>
  );
}

function Splash() {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-4">
      <img src={logo} alt="" className="size-16 animate-blink rounded-2xl" draggable={false} />
      <p className="text-sm text-dim">正在检查运行环境…</p>
    </div>
  );
}
