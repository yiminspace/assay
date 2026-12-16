export type ComposerKeyAction = "submit" | "cancel" | null;

export interface ComposerKeyEventLike {
  key: string;
  shiftKey: boolean;
  altKey: boolean;
  isComposing?: boolean;
  keyCode?: number;
}

/**
 * Resolve keyboard shortcuts inside the inline review comment textarea:
 * - `Enter` (without Shift/Alt, and outside IME composition) submits the comment.
 * - `Shift+Enter` falls through to the browser default (inserts a newline).
 * - `Escape` (outside IME composition) cancels/closes the composer.
 */
export function resolveComposerKeyAction(event: ComposerKeyEventLike): ComposerKeyAction {
  const imeComposing =
    Boolean(event.isComposing) || event.key === "Process" || event.keyCode === 229;
  if (imeComposing) {
    return null;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey) {
    return "submit";
  }
  if (event.key === "Escape") {
    return "cancel";
  }
  return null;
}
