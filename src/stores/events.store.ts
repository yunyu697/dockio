import { create } from "zustand";
import type { RuleFiredEvent } from "@/bridge/tauri";

export interface RuleEvent extends RuleFiredEvent {
  /** epoch milliseconds when the event reached the frontend. */
  fired_at: number;
}

const MAX_EVENTS = 20;
const STORAGE_KEY = "dockio.events";

/** Restore the last maintenance records so they survive a restart. */
function loadEvents(): RuleEvent[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as RuleEvent[]).slice(0, MAX_EVENTS) : [];
  } catch {
    return [];
  }
}

function saveEvents(events: RuleEvent[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(events));
  } catch {
    // Storage full or unavailable: keep the in-memory list, drop persistence.
  }
}

interface EventsState {
  events: RuleEvent[];
  push: (event: RuleFiredEvent) => void;
}

export const useEventsStore = create<EventsState>((set, get) => ({
  events: loadEvents(),
  push: (event) => {
    const next = [
      { ...event, fired_at: Date.now() },
      ...get().events,
    ].slice(0, MAX_EVENTS);
    saveEvents(next);
    set({ events: next });
  },
}));