import { ArrowLeft } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toneForGroup, type ToolGroup } from "@/lib/toolsCatalog";
import { HelpTip } from "@/components/HelpTip";

interface Props {
  title: string;
  subtitle?: string;
  group: ToolGroup;
  onBack: () => void;
  /** 左侧返回按钮文案；默认「实用工具」，二级详情页可改成返回上一层（如「连接列表」）。 */
  backLabel?: string;
  action?: React.ReactNode;
}

/**
 * 详情页统一头部。
 *
 * 2026-12-25 之前每个详情视图自写一份 `<PageHeader />`，返回按钮塞在下面那张卡的
 * 第一行，文案也各写各的（返回策略设置 / 返回启动项 / 返回…共十几种）。结果是同一
 * 个动作在 28 个页面上有 28 种位置和说法，标题行反而被「返回」占着。
 *
 * 现在只有一处：面包屑（返回 + 分类）一行，标题与副标题一行，操作靠右。分类徽标
 * 沿用网格的分类色，进详情后仍知道自己在哪一类；返回文案只说「实用工具」——它回
 * 的是工具页，落到哪一类由网格自己的筛选决定，别在这里替它承诺「全部」。
 */
export function DetailHeader({ title, subtitle, group, onBack, backLabel, action }: Props) {
  const { t } = useTranslation();
  return (
    <div className="detail-head">
      <div className="detail-crumb">
        <button type="button" className="detail-back" onClick={onBack}>
          <ArrowLeft className="h-3.5 w-3.5" />
          {backLabel ?? t("nav.tools")}
        </button>
        <span className="detail-crumb-sep" aria-hidden>
          ·
        </span>
        <span className={`detail-gbadge tile-${toneForGroup(group)}`}>
          <span className="detail-gdot" aria-hidden />
          {t(`tools.group.${group}`)}
        </span>
      </div>
      <div className="detail-titlerow">
        <div className="flex min-w-0 items-center gap-2">
          <h1 className="page-title">{title}</h1>
          {subtitle ? <HelpTip text={subtitle} /> : null}
        </div>
        {action}
      </div>
    </div>
  );
}
