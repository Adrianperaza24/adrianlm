import { describe, expect, it } from "vitest";
import { Model } from "flexlayout-react";
import { isMediaTab, isNoteTab, openFileTabs } from "./openTabs";

describe("openFileTabs", () => {
  it("lists file tabs once, visible first", () => {
    const model = Model.fromJson({
      global: {},
      borders: [],
      layout: {
        type: "row",
        children: [
          {
            type: "tabset",
            selected: 1,
            children: [
              { type: "tab", name: "a", component: "notebook", config: { filePath: "/w/a.md" } },
              { type: "tab", name: "l", component: "videoplayer", config: { filePath: "/w/l.mp4" } },
            ],
          },
          {
            type: "tabset",
            selected: 0,
            children: [
              { type: "tab", name: "b", component: "notebook", config: { filePath: "/w/b.md" } },
              { type: "tab", name: "a again", component: "notebook", config: { filePath: "/w/a.md" } },
              { type: "tab", name: "chat", component: "assistant", config: { conversationId: "c" } },
            ],
          },
        ],
      },
    });
    const tabs = openFileTabs(model);
    expect(tabs.map((t) => [t.name, t.visible])).toEqual([
      ["l.mp4", true],
      ["b.md", true],
      ["a.md", false],
    ]);
    expect(tabs.filter(isNoteTab).map((t) => t.name)).toEqual(["b.md", "a.md"]);
    expect(tabs.filter(isMediaTab).map((t) => t.filePath)).toEqual(["/w/l.mp4"]);
    expect(openFileTabs(null)).toEqual([]);
  });
});
