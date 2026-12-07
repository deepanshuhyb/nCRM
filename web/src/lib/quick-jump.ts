import type { NavItem } from "./nav";

/** Filter permitted navigation targets by label, description, or path. */
export function filterNavTargets(items: NavItem[], query: string): NavItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return items;
  return items.filter(
    (item) =>
      item.label.toLowerCase().includes(q) ||
      item.description.toLowerCase().includes(q) ||
      item.href.toLowerCase().includes(q),
  );
}
