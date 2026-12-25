/** The name of the open file, which can be changed in place. */
export function DocName({
  name,
  readOnly,
  onRename,
}: {
  name: string;
  readOnly: boolean;
  onRename: (name: string) => void;
}) {
  return (
    <input
      key={name}
      data-testid="doc-name"
      aria-label="File name"
      defaultValue={name}
      readOnly={readOnly}
      placeholder="Untitled"
      onFocus={(e) => e.currentTarget.select()}
      onBlur={(e) => {
        const typed = e.currentTarget.value.trim();
        if (typed && typed !== name) onRename(typed);
        else e.currentTarget.value = name;
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
        if (e.key === "Escape") {
          e.currentTarget.value = name;
          e.currentTarget.blur();
        }
        e.stopPropagation();
      }}
      className="-mx-1 h-6 max-w-36 min-w-10 truncate rounded-[4px] bg-transparent px-1 text-[13px] font-semibold text-ink outline-none [field-sizing:content] hover:bg-well focus:ring-1 focus:ring-accent"
    />
  );
}
