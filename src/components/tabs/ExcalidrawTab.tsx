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

export function ExcalidrawTab({ node }: Props) {
  const filePath: string = node.getConfig()?.filePath ?? "";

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

    const handleCustomDrop = (e: Event) => {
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
        const sceneX = (dropX - appState.scrollX) / appState.zoom.value;
        const sceneY = (dropY - appState.scrollY) / appState.zoom.value;

        if (isMd) {
          const rectId = `md-${Date.now()}`;
          const textId = `md-text-${Date.now()}`;
          const newElements = convertToExcalidrawElements([
            {
              type: "rectangle",
              x: sceneX,
              y: sceneY,
              width: 200,
              height: 60,
              strokeColor: "#c92a2a",
              backgroundColor: "#fff5f5",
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
              text: name,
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

    window.addEventListener("excalidraw-custom-drop", handleCustomDrop);
    return () => {
      window.removeEventListener("excalidraw-custom-drop", handleCustomDrop);
    };
  }, [excalidrawAPI]);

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
      />
    </div>
  );
}
