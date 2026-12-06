// What `import { Elm } from "./Main.elm"` gives main.ts: the app's flags and
// the ports it subscribes to. Written by hand, so it must follow the Elm side:
// the flags Main.elm decodes, and the `port` declarations in EventStream.elm
// and SearchPalette.elm.

/** Main.elm's flags. */
export interface Flags {
  /** The zones Settings offers. */
  timeZones: string[];
  /** The browser's own zone, used when the preferences name none. */
  browserTimeZone: string;
  /** The search palette's shortcut, as the sidebar shows it: "⌘K" or "Ctrl K". */
  searchShortcut: string;
}

/** A port that takes values from TypeScript into Elm. */
export interface IncomingPort<T> {
  send(value: T): void;
}

/**
 * The app's ports. Elm leaves out a port nothing subscribes to, so each may
 * be missing.
 */
export interface Ports {
  /** EventStream.elm: one server-sent event's JSON, which Elm decodes. */
  serverEvent?: IncomingPort<string>;
  /** EventStream.elm: whether the event stream is open. */
  eventStreamChanged?: IncomingPort<boolean>;
  /** SearchPalette.elm: the palette's shortcut was pressed. */
  searchShortcutPressed?: IncomingPort<null>;
}

export interface App {
  ports?: Ports;
}

export declare const Elm: {
  Main: {
    init(options: { flags: Flags }): App;
  };
};
