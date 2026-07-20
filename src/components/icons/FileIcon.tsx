import { useSettingsStore } from "../../store/settingsStore";
import { ICON_PACK_MAP, EXT_ICON_MAP } from "../../assets/iconPacks";
import type { FileNode } from "../../store/fileSystemStore";
import type { IconProps } from "../../assets/iconPacks";

interface FileIconProps extends IconProps {
  node: FileNode;
  isExpanded?: boolean;
}

export function FileIcon({ node, isExpanded = false, size = 14, className }: FileIconProps) {
  const iconPackId = useSettingsStore((s) => s.settings.iconPack);
  const pack = ICON_PACK_MAP[iconPackId] ?? ICON_PACK_MAP["default"];

  if (node.isDir) {
    const Icon = isExpanded ? pack.icons.folderOpen : pack.icons.folder;
    return <Icon size={size} className={className} />;
  }

  const ext = node.name.split(".").pop()?.toLowerCase() ?? "";
  const iconKey = EXT_ICON_MAP[ext] ?? "default";
  const Icon = pack.icons[iconKey];
  return <Icon size={size} className={className} />;
}
