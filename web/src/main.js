import "./main.css";
import { Elm } from "./Main.elm";

// <lux-modal> opens the <dialog> inside it as a modal as soon as Elm renders
// it: showModal() is a method call, which Elm can't make. Elm closes a dialog
// by no longer rendering it. See Ui/Dialog.elm.
customElements.define(
  "lux-modal",
  class extends HTMLElement {
    connectedCallback() {
      const dialog = this.querySelector(":scope > dialog");
      if (dialog && !dialog.open) dialog.showModal();
    }
  },
);

Elm.Main.init();
