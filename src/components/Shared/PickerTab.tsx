/**
 * One chip in a picker dialog's bar: a name, a count, and whether it is on.
 *
 * Shared by the editor's **Workspaces** and Figy Code's **Project**, which ask
 * the same question — everything, or only what is pinned — and had to ask it
 * with the same control once the second one grew favourites.
 *
 * Not `SegmentedTabs`: that is a pill sliding between equal segments, which is
 * for a choice where every option is a different *view* of one thing. Here the
 * two chips are a filter on a list, they are different widths because their
 * labels are, and each carries the figure that says how much is behind it.
 */

export function PickerTab({
  active,
  onClick,
  label,
  count,
  icon,
}: {
  active: boolean;
  onClick: () => void;
  label: string;
  count: number;
  icon?: React.ReactNode;
}) {
  return (
    <button
      className={`editor-workspace-tab flex items-center gap-1.5 px-2.5 py-1 rounded-md text-[11px] ${
        active ? "active" : ""
      }`}
      onClick={onClick}
      aria-pressed={active}
    >
      {icon}
      {label}
      <span className="editor-workspace-tab-count text-[10px]">{count}</span>
    </button>
  );
}
