import { type ReactNode, type Ref, type TextareaHTMLAttributes, useId, useLayoutEffect, useRef } from "react";
import { cx } from "../lib/cx";
import s from "./Field.module.css";

export interface TextareaProps extends TextareaHTMLAttributes<HTMLTextAreaElement> {
  /** Label above the field (13/500). Omit it only when `aria-label` names the field. */
  label?: ReactNode;
  /** Error below (13, destructive). Name the cause and one fix. */
  error?: ReactNode;
  /** Applied to the outer wrapper. */
  className?: string;
  /** Forces a visual state in the gallery: "hover" | "focus". */
  forceState?: "hover" | "focus";
  ref?: Ref<HTMLTextAreaElement>;
}

/**
 * Multi-line field that grows with its text. It sizes by setting `height`, never by
 * touching `value`, so the caret stays where the user left it.
 */
export function Textarea({ label, error, className, id, disabled, forceState, ref, rows = 1, onChange, ...rest }: TextareaProps) {
  const auto = useId();
  const areaId = id ?? auto;
  const noteId = `${areaId}-note`;
  const inner = useRef<HTMLTextAreaElement | null>(null);

  const grow = () => {
    const el = inner.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: re-measure whenever the text changes
  useLayoutEffect(grow, [rest.value, rest.defaultValue]);

  return (
    <div className={cx(s.field, className)}>
      {label ? (
        <label className={s.label} htmlFor={areaId}>
          {label}
        </label>
      ) : null}
      <div className={cx(s.box, s.areaBox, error ? s.invalid : undefined, disabled && s.disabled)} data-force={forceState}>
        <textarea
          ref={(el) => {
            inner.current = el;
            if (typeof ref === "function") ref(el);
            else if (ref) ref.current = el;
          }}
          id={areaId}
          rows={rows}
          className={cx(s.input, s.area)}
          disabled={disabled}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? noteId : undefined}
          onChange={(e) => {
            grow();
            onChange?.(e);
          }}
          {...rest}
        />
      </div>
      {error ? (
        <p id={noteId} className={s.error} role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
