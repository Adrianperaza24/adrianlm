import { useEffect, useRef, useState, type ComponentProps } from "react";
import { TabNode } from "flexlayout-react";
import { Excalidraw, convertToExcalidrawElements } from "@excalidraw/excalidraw";
import { invoke, convertFileSrc } from "@tauri-apps/api/core";

type OnChangeFn = NonNullable<ComponentProps<typeof Excalidraw>["onChange"]>;
type ExcalidrawElements = Parameters<OnChangeFn>[0];
type AppState = Parameters<OnChangeFn>[1];
type BinaryFiles = Parameters<OnChangeFn>[2];

interface Props {
  node: TabNode;
}

type ExcalidrawData = {
  elements: ExcalidrawElements;
  appState?: Partial<AppState>;
  files?: BinaryFiles;
};

import { useFileSystemStore } from "../../store/fileSystemStore";

import { join } from "@tauri-apps/api/path";

export function ExcalidrawTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";
  const rootPath = useFileSystemStore(s => s.rootPath);
  const openFile = useFileSystemStore(s => s.openFile);

  const [data, setData] = useState<ExcalidrawData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [excalidrawAPI, setExcalidrawAPI] = useState<any>(null);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const wrapperRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!filePath) return;
    invoke<string>("read_file_text", { path: filePath })
      .then((raw) => setData(JSON.parse(raw) as ExcalidrawData))
      .catch((e) => setError(String(e)));
  }, [filePath]);

  useEffect(() => {
    if (!excalidrawAPI) return;

    const handleCustomDrop = async (e: Event) => {
      const customEvent = e as CustomEvent;
      const { path, name, clientX, clientY } = customEvent.detail;
      
      const wrapper = wrapperRef.current;
      if (!wrapper) return;
      
      const rect = wrapper.getBoundingClientRect();
      if (
        clientX >= rect.left &&
        clientX <= rect.right &&
        clientY >= rect.top &&
        clientY <= rect.bottom
      ) {
        const isMd = name.endsWith(".md");
        const isMp4 = name.endsWith(".mp4");
        
        if (!isMd && !isMp4) return;

        const appState = excalidrawAPI.getAppState();
        const dropX = clientX - rect.left;
        const dropY = clientY - rect.top;
        const sceneX = (dropX / appState.zoom.value) - appState.scrollX;
        const sceneY = (dropY / appState.zoom.value) - appState.scrollY;

        if (isMd) {
          const rectId = `md-${Date.now()}`;
          const textId = `md-text-${Date.now()}`;
          
          let mdConfig = {
            rectangle: {
              width: 180,
              height: 40,
              strokeColor: "#000000",
              backgroundColor: "transparent",
              fillStyle: "hachure",
              strokeWidth: 1,
              strokeStyle: "solid",
              roughness: 0,
              opacity: 100,
              roundness: { type: 3 }
            } as any,
            text: {
              fontSize: 16,
              fontFamily: 1,
              textAlign: "center",
              verticalAlign: "middle",
              strokeColor: "#000000"
            } as any
          };

          if (rootPath) {
            try {
              const configPath = await join(rootPath, ".excalidraw-drop.json");
              // Read via the guarded Rust command; plugin-fs is scoped to $APPDATA.
              // A missing config file is the normal case and yields null.
              const configContent = await invoke<string>("read_file_text", { path: configPath })
                .catch(() => null);
              if (configContent !== null) {
                const parsed = JSON.parse(configContent);
                if (parsed.md) {
                  if (parsed.md.rectangle) mdConfig.rectangle = { ...mdConfig.rectangle, ...parsed.md.rectangle };
                  if (parsed.md.text) mdConfig.text = { ...mdConfig.text, ...parsed.md.text };
                }
              }
            } catch (err) {
              console.error("[ExcalidrawTab] Failed to read .excalidraw-drop.json", err);
            }
          }

          // Remove width and height from text config if it's there so Excalidraw auto-sizes
          const { width, height, ...textConfigWithoutSize } = mdConfig.text;

          const newElements = convertToExcalidrawElements([
            {
              type: "rectangle",
              x: sceneX,
              y: sceneY,
              boundElements: [{ type: "text", id: textId }],
              link: path,
              id: rectId,
              ...mdConfig.rectangle
            },
            {
              type: "text",
              x: sceneX + 10,
              y: sceneY + 10,
              text: name,
              baseline: 15,
              containerId: rectId,
              id: textId,
              ...textConfigWithoutSize
            }
          ]);
          excalidrawAPI.updateScene({
            elements: [...excalidrawAPI.getSceneElements(), ...newElements],
            commitToHistory: true
          });
        } else if (isMp4) {
          const objectUrl = convertFileSrc(path);
          
          const insertGenericVideoNode = () => {
            const rectId = `vid-${Date.now()}`;
            const textId = `vid-text-${Date.now()}`;
            const newElements = convertToExcalidrawElements([
              {
                type: "rectangle",
                x: sceneX,
                y: sceneY,
                width: 200,
                height: 60,
                strokeColor: "#2f9e44",
                backgroundColor: "#ebfbee",
                fillStyle: "solid",
                strokeWidth: 1,
                strokeStyle: "solid",
                roughness: 0,
                opacity: 100,
                roundness: { type: 3 },
                boundElements: [{ type: "text", id: textId }],
                link: path,
                id: rectId,
              },
              {
                type: "text",
                x: sceneX + 10,
                y: sceneY + 20,
                text: `🎬 ${name}`,
                fontSize: 16,
                fontFamily: 1,
                textAlign: "center",
                verticalAlign: "middle",
                containerId: rectId,
                id: textId,
              }
            ]);
            excalidrawAPI.updateScene({
              elements: [...excalidrawAPI.getSceneElements(), ...newElements],
              commitToHistory: true
            });
          };

          let timeoutFired = false;
          const fallbackTimer = setTimeout(() => {
            timeoutFired = true;
            insertGenericVideoNode();
          }, 8000);

          const video = document.createElement("video");
          video.src = objectUrl;
          video.crossOrigin = "anonymous";
          video.preload = "metadata";
          video.style.display = "none";
          document.body.appendChild(video);

          video.onloadedmetadata = () => {
            if (timeoutFired) return;
            video.currentTime = video.duration > 2 ? video.duration / 2 : 1.0;
          };

          video.onseeked = () => {
            if (timeoutFired) return;
            // Short paint delay for some codecs
            setTimeout(() => {
              if (timeoutFired) return;
              clearTimeout(fallbackTimer);
              try {
                const canvas = document.createElement("canvas");
                canvas.width = video.videoWidth;
                canvas.height = video.videoHeight;
                const ctx = canvas.getContext("2d");
                if (ctx) {
                  ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
                  const dataUrl = canvas.toDataURL("image/jpeg", 0.7);
                  const imageId = `img-${Date.now()}`;
                  
                  const newImage = convertToExcalidrawElements([{
                    type: "image",
                    x: sceneX,
                    y: sceneY,
                    width: 300,
                    height: 300 * (canvas.height / canvas.width),
                    fileId: imageId as any,
                    link: path,
                    id: `vid-img-${Date.now()}`,
                  }])[0];
                  
                  excalidrawAPI.addFiles([{
                    id: imageId,
                    dataURL: dataUrl,
                    mimeType: "image/jpeg",
                    created: Date.now(),
                    lastRetrieved: Date.now()
                  }]);
                  
                  excalidrawAPI.updateScene({
                    elements: [...excalidrawAPI.getSceneElements(), newImage],
                    commitToHistory: true
                  });
                }
              } catch (err) {
                console.error("[ExcalidrawTab] Thumbnail extraction failed:", err);
                insertGenericVideoNode();
              } finally {
                video.remove();
              }
            }, 150);
          };

          video.onerror = () => {
            if (timeoutFired) return;
            clearTimeout(fallbackTimer);
            insertGenericVideoNode();
            video.remove();
          };
        }
      }
    };

    window.addEventListener("excalidraw-custom-drop", handleCustomDrop as EventListener);
    return () => {
      window.removeEventListener("excalidraw-custom-drop", handleCustomDrop as EventListener);
    };
  }, [excalidrawAPI, rootPath]);

  function handleChange(
    elements: ExcalidrawElements,
    appState: AppState,
    files: BinaryFiles,
  ) {
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      const payload = JSON.stringify(
        {
          type: "excalidraw",
          version: 2,
          source: "adrianlm",
          elements,
          appState: {
            viewBackgroundColor: appState.viewBackgroundColor,
          },
          files,
        },
        null,
        2,
      );
      invoke("write_file_text", { path: filePath, content: payload }).catch(
        (e) => console.error("[ExcalidrawTab] save failed:", e),
      );
    }, 1000);
  }

  if (error) {
    return (
      <div className="flex h-full w-full flex-col items-center justify-center gap-2 p-6 text-center">
        <span className="text-xs text-red-400">Failed to load file</span>
        <span className="text-xs text-muted">{error}</span>
      </div>
    );
  }

  if (!data) {
    return (
      <div className="flex h-full w-full items-center justify-center text-xs text-muted select-none">
        Loading…
      </div>
    );
  }

  return (
    <div className="h-full w-full relative" ref={wrapperRef}>
      <Excalidraw
        excalidrawAPI={setExcalidrawAPI}
        initialData={{
          elements: data.elements,
          appState: {
            viewBackgroundColor:
              data.appState?.viewBackgroundColor ?? "#1e1e2e",
            theme: "dark",
          },
          files: data.files,
        }}
        onChange={handleChange}
        theme="dark"
        onLinkOpen={(element, event) => {
          if (element.link) {
            event.detail.nativeEvent.preventDefault();
            openFile(element.link);
          }
        }}
      />
    </div>
  );
}
