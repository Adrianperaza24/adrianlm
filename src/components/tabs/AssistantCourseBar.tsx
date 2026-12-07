import { useEffect, useRef, useState } from "react";
import { useAssistantStore, type Conversation } from "../../store/assistantStore";
import { useCourseIndexStore } from "../../store/courseIndexStore";
import { indexView, outcomeText, type IndexAction } from "../../lib/courseSearch";

/**
 * "Search course" for a course chat (R5): the toggle, the course index
 * status and Index / Update / Rebuild / Cancel. Rust runs the job
 * (`index_update`); progress comes from the shared course index store.
 */

const LABELS: Record<IndexAction, string> = { index: "Index course", update: "Update", rebuild: "Rebuild", cancel: "Cancel" };

const btn =
  "shrink-0 rounded px-1.5 py-0.5 text-[11px] text-secondary hover:bg-hover hover:text-primary disabled:opacity-40 disabled:hover:bg-transparent";

export function AssistantCourseBar({ convKey, conv }: { convKey: string; conv: Conversation }) {
  const setSearchCourse = useAssistantStore((s) => s.setSearchCourse);
  const course = conv.scope?.kind === "course" ? conv.scope.path : null;
  const st = useCourseIndexStore((s) => (course ? s.courses[course] : undefined));
  const { refresh, start, cancel, dismissConsent, get } = useCourseIndexStore();
  const state = st ?? (course ? get(course) : null);
  // Rebuild asks once more inline; the consent prompt repeats the last request.
  const [confirmRebuild, setConfirmRebuild] = useState(false);
  const lastRebuild = useRef(false);
  useEffect(() => {
    if (!confirmRebuild) return;
    const t = setTimeout(() => setConfirmRebuild(false), 4000);
    return () => clearTimeout(t);
  }, [confirmRebuild]);

  // Status on open, and again while a job started elsewhere is running.
  const otherJob = !!state?.status?.running && !state.running;
  useEffect(() => {
    if (!course) return;
    void refresh(course).catch(() => {});
    if (!otherJob) return;
    const t = setInterval(() => void refresh(course).catch(() => {}), 2000);
    return () => clearInterval(t);
  }, [course, otherJob, refresh]);

  if (!course || !state) return null;
  const view = indexView(state);
  const status = state.status;
  const name = status?.name ?? course.split("/").pop() ?? course;
  const busy = !!conv.requestId;

  const run = (action: IndexAction, allowCloud = false) => {
    if (action === "cancel") {
      void cancel(course);
      return;
    }
    const rebuild = action === "rebuild";
    if (rebuild && status?.exists && !status.stale && !confirmRebuild && !allowCloud) {
      setConfirmRebuild(true);
      return;
    }
    setConfirmRebuild(false);
    lastRebuild.current = rebuild;
    void start(course, { rebuild, allowCloud }).catch(() => {});
  };

  const result = outcomeText(state);
  return (
    <div className="flex flex-col gap-1 border-b border-subtle px-2 py-1">
      <div className="flex items-center gap-2 text-[11px]">
        <label
          className={`flex shrink-0 items-center gap-1 ${view.searchable ? "cursor-pointer text-secondary" : "text-muted"}`}
          title={view.searchable ? `Search ${name} for each question and cite what was used` : "Index the course first"}
        >
          <input
            type="checkbox"
            className="accent-accent"
            checked={conv.searchCourse && view.searchable}
            disabled={!view.searchable || busy}
            onChange={(e) => setSearchCourse(convKey, e.target.checked)}
          />
          Search course
        </label>
        <span className={`min-w-0 flex-1 truncate ${view.problem ? "text-amber-400" : "text-muted"}`} title={view.text}>
          {view.text}
        </span>
        {view.actions.map((a) => (
          <button
            key={a}
            type="button"
            className={btn}
            disabled={a !== "cancel" && busy}
            title={a === "rebuild" ? "Embed every passage again" : undefined}
            onClick={() => run(a)}
          >
            {a === "rebuild" && confirmRebuild ? "Rebuild all?" : LABELS[a]}
          </button>
        ))}
      </div>
      {view.progress !== null && (
        <div className="h-1 overflow-hidden rounded-full bg-overlay">
          <div className="h-full rounded-full bg-accent transition-all" style={{ width: `${Math.round(view.progress * 100)}%` }} />
        </div>
      )}
      {state.needsConsent && (
        <div role="alert" className="flex items-center gap-2 rounded bg-amber-500/10 px-2 py-1 text-[11px] text-amber-400">
          <span className="flex-1">
            The embedding provider is not on this computer: indexing sends the whole text of {name} to it once.
          </span>
          <button type="button" className={btn} onClick={() => run(lastRebuild.current ? "rebuild" : "index", true)}>
            Send and index
          </button>
          <button type="button" className={btn} onClick={() => dismissConsent(course)}>
            Not now
          </button>
        </div>
      )}
      {result && !state.running && !state.needsConsent && (
        <span className={`text-[11px] ${state.error ? "text-red-400" : "text-muted"}`} title={state.outcome?.skipped.map((s) => `${s.path}: ${s.reason}`).join("\n")}>
          {result}
        </span>
      )}
    </div>
  );
}
