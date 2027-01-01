interface Props {
  title: string;
  action?: React.ReactNode;
}

export function PageHeader({ title, action }: Props) {
  return (
    <div className="mb-6 flex items-start justify-between gap-4">
      <h1 className="page-title">{title}</h1>
      {action}
    </div>
  );
}
