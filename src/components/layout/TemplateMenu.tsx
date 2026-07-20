import { useState, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { getTemplates, createFromTemplate, createEmptyFile, createEmptyFolder, type TemplateEntry } from "../../lib/templateEngine";
import { stat } from "@tauri-apps/plugin-fs";
import { dirname } from "@tauri-apps/api/path";
import { useFileSystemStore } from "../../store/fileSystemStore";

interface TemplateMenuProps {
  isOpen: boolean;
  onClose: () => void;
  anchorRect: DOMRect | null;
}

type MenuMode = "main" | "file-templates" | "folder-templates" | "prompt";

export function TemplateMenu({ isOpen, onClose, anchorRect }: TemplateMenuProps) {
  const [templates, setTemplates] = useState<TemplateEntry[]>([]);
  const [mode, setMode] = useState<MenuMode>("main");
  const [promptType, setPromptType] = useState<"file" | "folder" | "template">("file");
  const [selectedTemplate, setSelectedTemplate] = useState<TemplateEntry | null>(null);
  const [inputValue, setInputValue] = useState("");
  
  const rootPath = useFileSystemStore(s => s.rootPath);
  const selectedPath = useFileSystemStore(s => s.selectedPath);
  const triggerRefresh = useFileSystemStore(s => s.triggerRefresh);
  
  const menuRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (isOpen) {
      setMode("main");
      setInputValue("");
      if (rootPath) {
        getTemplates(rootPath).then(setTemplates).catch(console.error);
      }
    }
  }, [isOpen, rootPath]);

  // Handle clicking outside
  useEffect(() => {
    function handleClickOutside(e: MouseEvent) {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onClose();
      }
    }
    if (isOpen) {
      document.addEventListener("mousedown", handleClickOutside);
    }
    return () => document.removeEventListener("mousedown", handleClickOutside);
  }, [isOpen, onClose]);

  // Focus input when prompt shows
  useEffect(() => {
    if (mode === "prompt" && inputRef.current) {
      inputRef.current.focus();
    }
  }, [mode]);

  if (!isOpen || !anchorRect) return null;

  const targetDir = selectedPath ?? rootPath;
  if (!targetDir) return null;

  const handleCreate = async () => {
    if (!inputValue.trim()) return;
    try {
      let actualTargetDir = targetDir;
      try {
        const fileInfo = await stat(targetDir);
        if (fileInfo.isFile) {
          actualTargetDir = await dirname(targetDir);
        }
      } catch (e) {
        // ignore stat errors
      }

      if (promptType === "file") {
        await createEmptyFile(actualTargetDir, inputValue.trim());
      } else if (promptType === "folder") {
        await createEmptyFolder(actualTargetDir, inputValue.trim());
      } else if (promptType === "template" && selectedTemplate) {
        await createFromTemplate(selectedTemplate.path, actualTargetDir, inputValue.trim(), selectedTemplate.isDir);
      }
      triggerRefresh();
      onClose();
    } catch (e) {
      console.error("[TemplateMenu] Create failed:", e);
    }
  };

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") handleCreate();
    if (e.key === "Escape") {
      setMode("main");
      setInputValue("");
    }
  };

  const fileTemplates = templates.filter(t => !t.isDir);
  const folderTemplates = templates.filter(t => t.isDir);

  const menuWidth = 220; // matches min-w-[220px]
  let menuTop = anchorRect.bottom + 4;
  let menuLeft = anchorRect.left;

  // Clamp to window bounds
  if (menuLeft + menuWidth > window.innerWidth) {
    menuLeft = window.innerWidth - menuWidth - 8;
  }
  if (menuLeft < 8) menuLeft = 8;
  
  const renderContent = () => {
    if (mode === "prompt") {
      return (
        <div className="p-3 flex flex-col gap-2 bg-hover">
          <label className="text-xs font-medium text-primary">
            {promptType === "file" ? "New File Name" : promptType === "folder" ? "New Folder Name" : `Create from '${selectedTemplate?.name}'`}
          </label>
          <input
            ref={inputRef}
            type="text"
            className="px-2 py-1 bg-surface border border-subtle rounded text-primary focus:outline-none focus:border-accent"
            placeholder={promptType === "template" ? "Enter title/name..." : "name..."}
            value={inputValue}
            onChange={e => setInputValue(e.target.value)}
            onKeyDown={handleKeyDown}
          />
          <div className="flex justify-end gap-2 mt-1">
            <button className="text-xs hover:text-primary" onClick={() => setMode("main")}>Cancel</button>
            <button className="text-xs text-accent hover:text-accent/80 font-medium" onClick={handleCreate}>Create</button>
          </div>
        </div>
      );
    }

    if (mode === "file-templates" || mode === "folder-templates") {
      const list = mode === "file-templates" ? fileTemplates : folderTemplates;
      return (
        <div className="py-1">
          <button 
            className="w-full text-left px-3 py-1.5 hover:bg-hover text-muted hover:text-primary flex items-center gap-2 text-xs border-b border-subtle mb-1"
            onClick={() => setMode("main")}
          >
            ← Back
          </button>
          {list.length === 0 ? (
            <div className="px-3 py-2 text-xs text-muted">No templates found.</div>
          ) : (
            list.map(t => (
              <button 
                key={t.name}
                className="w-full text-left px-3 py-1.5 hover:bg-hover hover:text-primary flex items-center gap-2 truncate"
                onClick={() => { setSelectedTemplate(t); setPromptType("template"); setMode("prompt"); }}
                title={t.name}
              >
                <span className="truncate">{t.name}</span>
              </button>
            ))
          )}
        </div>
      );
    }

    // mode === "main"
    return (
      <div className="py-1">
        <button 
          className="w-full text-left px-3 py-1.5 hover:bg-hover hover:text-primary flex items-center gap-2"
          onClick={() => { setPromptType("file"); setMode("prompt"); }}
        >
          New File
        </button>
        {fileTemplates.length > 0 && (
          <button 
            className="w-full text-left px-3 py-1.5 hover:bg-hover hover:text-primary flex items-center gap-2 text-xs text-accent"
            onClick={() => setMode("file-templates")}
          >
            ↳ New File from Template...
          </button>
        )}
        
        <div className="h-px bg-subtle my-1" />
        
        <button 
          className="w-full text-left px-3 py-1.5 hover:bg-hover hover:text-primary flex items-center gap-2"
          onClick={() => { setPromptType("folder"); setMode("prompt"); }}
        >
          New Folder
        </button>
        {folderTemplates.length > 0 && (
          <button 
            className="w-full text-left px-3 py-1.5 hover:bg-hover hover:text-primary flex items-center gap-2 text-xs text-accent"
            onClick={() => setMode("folder-templates")}
          >
            ↳ New Folder from Template...
          </button>
        )}
      </div>
    );
  };

  return createPortal(
    <div 
      ref={menuRef}
      className="fixed z-50 bg-surface border border-subtle rounded shadow-lg overflow-hidden flex flex-col text-sm text-secondary min-w-[220px]"
      style={{ top: menuTop, left: menuLeft }}
    >
      {renderContent()}
    </div>,
    document.body
  );
}
