import { api, errorMessage, isUnreachable } from "@/lib/api";
import { useOfflineQueue } from "@/lib/store";

let running = false;

// Send queued orders. Safe to repeat: the server stores each order id only once.
// Orders the server refused are skipped unless `retryFailed` is set, so one bad order
// never holds up the rest.
export async function syncQueue(retryFailed = false): Promise<void> {
  if (running) return;
  running = true;
  try {
    const { queue, dequeue, fail } = useOfflineQueue.getState();
    for (const order of queue) {
      if (order.error && !retryFailed) continue;
      try {
        await api.createOrder({
          id: order.id,
          lines: order.lines,
          payment: order.payment,
          note: order.note,
          paid: order.paid,
          offline: true,
          created_at: order.createdAt,
        });
        dequeue(order.id);
      } catch (e) {
        if (isUnreachable(e)) break;
        fail(order.id, errorMessage(e));
      }
    }
  } finally {
    running = false;
  }
}
