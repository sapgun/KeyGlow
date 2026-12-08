// Layout packs (HHKB, Alice, split): builtin JSON layouts that register
// through registerLayoutPack instead of BUILTIN_LAYOUTS, so the pack
// concept stays separate from the 5 ANSI + ISO + JIS builtins. The
// registry on the Rust side (layout_registry.rs) has no pack
// distinction — all shipped JSON files are builtin ids there, which is
// what keeps import collisions rejected on both sides.
//
// This module has a side effect (registration) and must be imported
// before the app renders; main.tsx imports it first. Importing it in
// tests registers the packs for that module instance.
import { registerLayoutPack } from "./layouts";
import type { KeyboardLayout } from "../types/keyboard";
import hhkb from "../layouts/hhkb.json";
import alice from "../layouts/alice.json";
import split from "../layouts/split.json";

export const PACK_LAYOUTS: KeyboardLayout[] = [
  hhkb as KeyboardLayout,
  alice as KeyboardLayout,
  split as KeyboardLayout,
];

registerLayoutPack(PACK_LAYOUTS);
