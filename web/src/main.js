import "./main.css";
import { Elm } from "./Main.elm";

// <lux-modal> opens the <dialog> inside it as a modal as soon as Elm renders
// it: showModal() is a method call, which Elm can't make. Elm closes a dialog
// by no longer rendering it, which skips the browser's own close, so focus is
// handed back here to whatever had it before. See Ui/Dialog.elm.
customElements.define(
  "lux-modal",
  class extends HTMLElement {
    connectedCallback() {
      const dialog = this.querySelector(":scope > dialog");
      if (!dialog || dialog.open) return;
      this.returnFocusTo = document.activeElement;
      dialog.showModal();
    }

    disconnectedCallback() {
      // The opener may have gone too (a removed library's button).
      if (this.returnFocusTo?.isConnected) this.returnFocusTo.focus();
      this.returnFocusTo = null;
    }
  },
);

Elm.Main.init();
