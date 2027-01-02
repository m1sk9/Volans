export {};

/** Asks before the hidden books are opened by mistake. It protects nothing. */
function askBefore(tab: HTMLAnchorElement, dialog: HTMLDialogElement, open: HTMLAnchorElement) {
  const ask = (event: MouseEvent): void => {
    event.preventDefault();
    const elsewhere = event.button === 1 || event.metaKey || event.ctrlKey || event.shiftKey;
    open.target = elsewhere ? "_blank" : "";
    open.rel = elsewhere ? "noopener" : "";
    if (!dialog.open) {
      dialog.showModal();
    }
  };
  tab.addEventListener("click", ask);
  tab.addEventListener("auxclick", (event) => {
    if (event.button === 1) {
      ask(event);
    }
  });

  dialog.querySelector("#ask-cancel")?.addEventListener("click", () => dialog.close());
  // Closed before the page is left, or it would be open after going back.
  open.addEventListener("click", () => dialog.close());
  // Not `closedby`, which Safari does not have.
  let isOutside = false;
  dialog.addEventListener("pointerdown", (event) => {
    isOutside = event.target === dialog;
  });
  dialog.addEventListener("click", (event) => {
    // The second press of a double click on the tab lands here too.
    if (isOutside && event.target === dialog && event.detail < 2) {
      dialog.close();
    }
  });
  // The browser does it only for what had the focus, and Safari gives none to a
  // link that is pressed.
  dialog.addEventListener("close", () => tab.focus({ preventScroll: true }));
}

const tab = document.getElementById("to-hidden");
const dialog = document.getElementById("ask");
const open = document.getElementById("ask-open");
if (
  tab instanceof HTMLAnchorElement &&
  dialog instanceof HTMLDialogElement &&
  open instanceof HTMLAnchorElement
) {
  askBefore(tab, dialog, open);
}
