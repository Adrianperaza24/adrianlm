import { vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";

type Args = Record<string, unknown>;
type Handler = (args: Args) => unknown;

export const invokeMock = vi.mocked(invoke);

/** Every command not scripted by a test rejects. */
export function resetInvoke(): void {
  invokeMock.mockReset();
  invokeMock.mockImplementation(async (cmd: string) => {
    throw new Error(`unmocked invoke: ${cmd}`);
  });
}

/**
 * Scripts `invoke` by command name. A handler's return value resolves the
 * call; a thrown error rejects it.
 */
export function mockCommands(handlers: Record<string, Handler>): void {
  invokeMock.mockImplementation(async (cmd: string, args?: unknown) => {
    const handler = handlers[cmd];
    if (!handler) throw new Error(`unmocked invoke: ${cmd}`);
    return handler((args ?? {}) as Args);
  });
}

/** Arguments of every call to `cmd`, in order. */
export function callsTo(cmd: string): Args[] {
  return invokeMock.mock.calls
    .filter(([c]) => c === cmd)
    .map(([, args]) => (args ?? {}) as Args);
}
