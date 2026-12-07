import { describe, expect, it } from "vitest";
import { callsTo, mockCommands } from "../test/tauri";
import { courseStatus, ensureCourseWhiteboard, markCourse, resolveCourse } from "./course";

describe("course commands", () => {
  it("pass the argument names the Rust commands expect", async () => {
    mockCommands({
      resolve_course: () => "/w",
      mark_course: () => "/w/a",
      ensure_course_whiteboard: () => "/w/.adrianlm/whiteboard.excalidraw",
      course_status: () => ({ hasWhiteboard: true }),
    });
    expect(await courseStatus("/w/a")).toEqual({ hasWhiteboard: true });
    expect(callsTo("course_status")).toEqual([{ folder: "/w/a" }]);
    expect(await resolveCourse("/w/a/b.md")).toBe("/w");
    expect(await markCourse("/w/a")).toBe("/w/a");
    expect(await ensureCourseWhiteboard("/w/a")).toBe("/w/.adrianlm/whiteboard.excalidraw");
    expect(callsTo("resolve_course")).toEqual([{ path: "/w/a/b.md" }]);
    expect(callsTo("mark_course")).toEqual([{ folder: "/w/a" }]);
    expect(callsTo("ensure_course_whiteboard")).toEqual([{ folder: "/w/a" }]);
  });
});
