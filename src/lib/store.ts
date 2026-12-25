import { create } from "zustand";
import { persist } from "zustand/middleware";

export type Unit = "pcs" | "kg" | "service";

export interface OrderLine {
  itemId: string;
  name: string;
  unit: Unit;
  qty: number;
  unitPrice: number;
  note: string;
}

export interface OfflineOrder {
  id: string;
  lines: {
    item_id: string;
    name: string;
    unit: string;
    qty: number;
    unit_price: number;
    note?: string;
  }[];
  payment: string;
  note?: string;
  paid?: number;
  createdAt: string;
  error?: string; // refused by the server; waits for a manual retry
}

interface CartState {
  lines: OrderLine[];
  // Order id for the current cart. Kept across reloads so paying again after a lost
  // response cannot create a second order. Any change to the cart starts a new one.
  checkoutId: string | null;
  beginCheckout: () => string;
  settle: (paid: OrderLine[]) => void;
  reprice: (items: { id: string; name: string; price: number }[]) => void;
  shiftOpen: boolean;
  shiftFloat: number;
  add: (item: { itemId: string; name: string; unit: Unit; unitPrice: number }) => void;
  inc: (itemId: string) => void;
  dec: (itemId: string) => void;
  setQty: (itemId: string, qty: number) => void;
  setNote: (itemId: string, note: string) => void;
  remove: (itemId: string) => void;
  clear: () => void;
  openShift: (float?: number) => void;
  closeShift: () => void;
}

// crypto.randomUUID is missing on plain http (LAN) pages, getRandomValues is not.
function newOrderId(): string {
  const hex = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) =>
    b.toString(16).padStart(2, "0")
  ).join("");
  return hex.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, "$1-$2-$3-$4-$5");
}

export const useCart = create<CartState>()(
  persist(
    (set, get) => ({
      lines: [],
      checkoutId: null,
      beginCheckout: () => {
        const id = get().checkoutId ?? newOrderId();
        set({ checkoutId: id });
        return id;
      },
      // Take the paid quantities out, keeping anything added while paying.
      settle: (paid) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines
            .map((l) => {
              const done = paid.find((p) => p.itemId === l.itemId);
              return done ? { ...l, qty: l.qty - done.qty } : l;
            })
            .filter((l) => l.qty > 0),
        })),
      reprice: (items) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines.map((l) => {
            const item = items.find((i) => i.id === l.itemId);
            return item ? { ...l, name: item.name, unitPrice: item.price } : l;
          }),
        })),
      shiftOpen: false,
      shiftFloat: 0,
      add: (item) =>
        set((s) => {
          const found = s.lines.find((l) => l.itemId === item.itemId);
          if (found) {
            return {
              checkoutId: null,
              lines: s.lines.map((l) =>
                l.itemId === item.itemId ? { ...l, qty: l.qty + 1 } : l
              ),
            };
          }
          return {
            checkoutId: null,
            lines: [
              ...s.lines,
              {
                itemId: item.itemId,
                name: item.name,
                unit: item.unit,
                qty: 1,
                unitPrice: item.unitPrice,
                note: "",
              },
            ],
          };
        }),
      inc: (itemId) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines.map((l) =>
            l.itemId === itemId ? { ...l, qty: l.qty + 1 } : l
          ),
        })),
      dec: (itemId) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines
            .map((l) =>
              l.itemId === itemId ? { ...l, qty: l.qty - 1 } : l
            )
            .filter((l) => l.qty > 0),
        })),
      setQty: (itemId, qty) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines
            .map((l) => (l.itemId === itemId ? { ...l, qty } : l))
            .filter((l) => l.qty > 0),
        })),
      setNote: (itemId, note) =>
        set((s) => ({
          checkoutId: null,
          lines: s.lines.map((l) =>
            l.itemId === itemId ? { ...l, note } : l
          ),
        })),
      remove: (itemId) =>
        set((s) => ({ checkoutId: null, lines: s.lines.filter((l) => l.itemId !== itemId) })),
      clear: () => set({ checkoutId: null, lines: [] }),
      openShift: (float = 0) => set({ shiftOpen: true, shiftFloat: float }),
      closeShift: () => set({ shiftOpen: false, shiftFloat: 0 }),
    }),
    { name: "gpos-cart" }
  )
);

interface OfflineQueueState {
  queue: OfflineOrder[];
  enqueue: (order: OfflineOrder) => void;
  dequeue: (id: string) => void;
  fail: (id: string, error: string) => void;
  clearQueue: () => void;
}

export const useOfflineQueue = create<OfflineQueueState>()(
  persist(
    (set) => ({
      queue: [],
      enqueue: (order) => set((s) => ({ queue: [...s.queue, order] })),
      dequeue: (id) => set((s) => ({ queue: s.queue.filter((o) => o.id !== id) })),
      fail: (id, error) =>
        set((s) => ({ queue: s.queue.map((o) => (o.id === id ? { ...o, error } : o)) })),
      clearQueue: () => set({ queue: [] }),
    }),
    { name: "gpos-offline-queue" }
  )
);

export function lineTotal(l: OrderLine): number {
  return l.qty * l.unitPrice;
}

export function cartTotal(lines: OrderLine[]): number {
  return lines.reduce((sum, l) => sum + lineTotal(l), 0);
}
