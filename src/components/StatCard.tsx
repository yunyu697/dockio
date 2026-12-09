interface Props {
  title: string;
  value: string;
  hint?: string;
  icon?: React.ReactNode;
  /** Gradient tile flavour for the icon block, e.g. "blue" | "teal" | "violet". */
  tone?: string;
  children?: React.ReactNode;
}

export function StatCard({ title, value, hint, icon, tone = "blue", children }: Props) {
  return (
    <div className="card flex flex-col">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-callout text-secondary">
            {icon && <div className={`tile tile-${tone} tile-sm`}>{icon}</div>}
            <span className="truncate">{title}</span>
          </div>
          <div className="kpi-value mt-2.5 truncate">{value}</div>
          {hint && <div className="mt-1 text-footnote text-secondary">{hint}</div>}
        </div>
      </div>
      {children}
    </div>
  );
}
