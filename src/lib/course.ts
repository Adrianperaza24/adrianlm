import { invoke } from "@tauri-apps/api/core";

/** Course model (roadmap §4); the logic lives in Rust (`course.rs`). */

/** The course folder `path` belongs to: nearest `.adrianlm/` ancestor, else the workspace root. */
export function resolveCourse(path: string): Promise<string> {
  return invoke<string>("resolve_course", { path });
}

/** "Mark as course": creates `<folder>/.adrianlm/`. */
export function markCourse(folder: string): Promise<string> {
  return invoke<string>("mark_course", { folder });
}

/** Path of the course whiteboard for `folder`, created empty on first use. */
export function ensureCourseWhiteboard(folder: string): Promise<string> {
  return invoke<string>("ensure_course_whiteboard", { folder });
}
