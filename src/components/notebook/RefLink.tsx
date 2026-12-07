import { useEffect, useState, type ReactNode } from "react";
import { checkRef, openReference, type ParsedRef } from "../../lib/references";

function anchorLabel(r: ParsedRef): string {
  if (!r.anchor) return "";
  if (r.anchor.kind === "heading") return ` › ${r.anchor.slug}`;
  if (r.anchor.kind === "page") return `, page ${r.anchor.page}`;
  const s = Math.floor(r.anchor.seconds);
  const h = Math.floor(s / 3600);
  const mm = String(Math.floor((s % 3600) / 60)).padStart(h ? 2 : 1, "0");
  return ` at ${h ? `${h}:` : ""}${mm}:${String(s % 60).padStart(2, "0")}`;
}

/**
 * A reference link (L8). Rendered as plain text until Rust confirms the
 * path; stays plain text if it is outside the workspace, denied or missing.
 */
export function RefLink({ parsed, children }: { parsed: ParsedRef; children: ReactNode }) {
  const [abs, setAbs] = useState<string | null | undefined>(undefined);

  useEffect(() => {
    let live = true;
    setAbs(undefined);
    checkRef(parsed.path).then((a) => live && setAbs(a));
    return () => {
      live = false;
    };
  }, [parsed.path]);

  if (!abs) {
    return (
      <span className="ref-unresolved" title={abs === null ? `Not available: ${parsed.path}` : undefined}>
        {children}
      </span>
    );
  }
  return (
    <a
      href="#"
      className="ref-link"
      title={`Open ${parsed.path}${anchorLabel(parsed)}`}
      onClick={(e) => {
        e.preventDefault();
        openReference(abs, parsed.anchor);
      }}
    >
      {children}
    </a>
  );
}
