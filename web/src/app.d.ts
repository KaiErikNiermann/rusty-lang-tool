// See https://svelte.dev/docs/kit/types#app.d.ts
declare global {
  namespace App {
    // interface Error {}
    // interface Locals {}
    // interface PageData {}
    // interface Platform {}
  }
}

export {};

declare module "*.md" {
  import type { Component } from "svelte";
  const content: Component;
  export default content;
  export const metadata: Readonly<Record<string, unknown>>;
}
