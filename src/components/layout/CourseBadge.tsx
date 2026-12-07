import type { CourseMarks } from "../../lib/course";

/** Marks a course folder in the explorer; the tooltip says whether it has a whiteboard. */
export function CourseBadge({ marks }: { marks: CourseMarks }) {
  const label = marks.hasWhiteboard ? "Course · whiteboard created" : "Course · no whiteboard yet";
  return (
    <span
      className="shrink-0 inline-flex items-center gap-0.5 text-accent"
      title={label}
      aria-label={label}
      role="img"
    >
      <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5">
        <path d="M1.5 6L8 3l6.5 3L8 9z" />
        <path d="M4 7.5V11c1 1 2.5 1.5 4 1.5s3-.5 4-1.5V7.5" />
      </svg>
      {marks.hasWhiteboard && (
        <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6">
          <rect x="2" y="2.5" width="12" height="8.5" rx="1" />
          <path d="M5 14l3-3 3 3" />
        </svg>
      )}
    </span>
  );
}
