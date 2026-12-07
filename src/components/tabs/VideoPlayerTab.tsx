import { TabNode } from "flexlayout-react";
import { MediaPlayerTab } from "./MediaPlayerTab";

interface Props {
  node: TabNode;
}

export function VideoPlayerTab({ node }: Props) {
  return <MediaPlayerTab node={node} kind="video" />;
}
