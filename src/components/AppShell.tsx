import { useEffect, useState, type ReactNode } from "react";
import { Sidebar } from "./Sidebar";
import { useOfflineQueue } from "@/lib/store";
import { syncQueue } from "@/lib/sync";
import { CloudUpload, WifiOff } from "lucide-react";

export function AppShell({ children }: { children: ReactNode }) {
  const queue = useOfflineQueue((s) => s.queue);
  const [syncing, setSyncing] = useState(false);
  const failed = queue.filter((o) => o.error);

  const sync = async () => {
    setSyncing(true);
    await syncQueue(true);
    setSyncing(false);
  };

  useEffect(() => {
    // The browser only reports "online" when its own network returns, not when the
    // server does, so also try on load and every 30 seconds.
    const auto = () => void syncQueue();
    auto();
    const timer = setInterval(auto, 30_000);
    window.addEventListener("online", auto);
    return () => {
      clearInterval(timer);
      window.removeEventListener("online", auto);
    };
  }, []);

  return (
    <div className="flex min-h-screen flex-col lg:flex-row">
      <Sidebar />
      <div className="flex flex-1 min-w-0 overflow-x-hidden flex-col pt-10 pb-24 lg:pt-0 lg:pb-0">
        {queue.length > 0 && (
          <div className="flex items-center justify-between bg-surface-2 px-4 py-2 text-xs text-brand-ink border-b border-border">
            <div className="flex items-center gap-2">
              <WifiOff size={14} className="text-warn shrink-0" />
              <span>
                <strong>{queue.length}</strong> transaksi offline tersimpan di perangkat.
                {failed.length > 0 && (
                  <span className="text-error">
                    {" "}
                    {failed.length} ditolak: {failed[0].error}
                  </span>
                )}
              </span>
            </div>
            <button
              onClick={sync}
              disabled={syncing}
              className="press flex items-center gap-1 font-semibold text-brand hover:underline disabled:opacity-50"
            >
              <CloudUpload size={14} />
              {syncing ? "Menyinkronkan…" : "Sinkronkan Sekarang"}
            </button>
          </div>
        )}
        {children}
      </div>
    </div>
  );
}
