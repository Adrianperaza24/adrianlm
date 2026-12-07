import { TabNode } from "flexlayout-react";
import { FilePanel } from "./FilePanel";
import { VideoPlayerTab } from "../tabs/VideoPlayerTab";
import { AudioPlayerTab } from "../tabs/AudioPlayerTab";
import { PDFViewerTab } from "../tabs/PDFViewerTab";
import { NotebookTab } from "../tabs/NotebookTab";
import { ExcalidrawTab } from "../tabs/ExcalidrawTab";
import { AssistantTab } from "../tabs/AssistantTab";

const BlankTab = () => (
  <div className="flex h-full w-full items-center justify-center text-muted text-sm select-none">
    <span>No content</span>
  </div>
);

const COMPONENT_MAP: Record<string, React.ComponentType<{ node: TabNode }>> = {
  blank:       ({ node: _ }) => <BlankTab />,
  // The left-border panel (id "sidebar-panel") hosts an assistant too.
  sidebar:     (props) => <AssistantTab {...props} />,
  assistant:   (props) => <AssistantTab {...props} />,
  activity:    ({ node: _ }) => <FilePanel />,
  videoplayer: (props) => <VideoPlayerTab {...props} />,
  audioplayer: (props) => <AudioPlayerTab {...props} />,
  pdfviewer:   (props) => <PDFViewerTab {...props} />,
  notebook:    (props) => <NotebookTab {...props} />,
  excalidraw:  (props) => <ExcalidrawTab {...props} />,
};

export function tabFactory(node: TabNode): React.ReactNode {
  const component = node.getComponent() ?? "blank";
  const Component = COMPONENT_MAP[component];

  if (!Component) {
    console.warn(`[TabFactory] Unknown component type: "${component}"`);
    return <BlankTab />;
  }

  return <Component node={node} />;
}
