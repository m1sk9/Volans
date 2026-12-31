// Not `@types/node`: the tests need no packages, and these few lines suffice.
declare module "node:test" {
  export const mock: {
    method<T extends object>(object: T, name: keyof T, replacement: unknown): void;
    timers: { enable(options: { apis: string[] }): void; tick(milliseconds: number): void };
  };
  export function test(name: string, body: () => void | Promise<void>): void;
}
declare module "node:assert/strict" {
  const assert: {
    equal(actual: unknown, expected: unknown): void;
    deepEqual(actual: unknown, expected: unknown): void;
  };
  export default assert;
}
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function readFileSync(path: string): Uint8Array;
}
declare module "node:module" {
  export function stripTypeScriptTypes(code: string): string;
}
declare module "node:url" {
  export function fileURLToPath(url: URL): string;
}
declare module "node:vm" {
  export function runInNewContext(code: string, globals: object): unknown;
}
interface ImportMeta {
  url: string;
}
