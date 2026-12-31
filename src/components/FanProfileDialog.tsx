import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { AlertTriangle, ArrowRight, Check, ChevronDown, Plus, Search, Trash2, X } from "lucide-react";
import type { FanChannel, FanProfile, FanProfileSource } from "@/bridge/tauri";
import { CurvePreview, TrackPreview } from "@/components/FanCharts";
import { buildSourceGroups, friendlySourceName, rememberSourceId, type SourceGroup } from "@/lib/fanSources";

export type FanDraft = {
  id: string;
  name: string;
  kind: "static" | "curve";
  targets: string[];
  percent: number;
  source: string;
  points: [number, number][];
  hysteresisPercent: number;
  startDelaySec: number;
  /** 一轮最多改多少个百分点（FanControl 的 step，默认 8；100 = 不限）。 */
  stepPercent: number;
  /** 起转阈值：从 0 起步时至少抬到这里，0 = 不启用。 */
  startPercent: number;
  /** 停转阈值：目标低于它就归 0，0 = 不启用。 */
  stopPercent: number;
  enabled: boolean;
  editing: boolean;
};

interface FanProfileDialogProps {
  draft: FanDraft;
  onChange: (next: FanDraft) => void;
  onSwitchKind: (kind: "static" | "curve") => void;
  onSave: () => void;
  onClose: () => void;
  busy: boolean;
  /** 服务没起来 / 还在读缓存：能看不能写。 */
  locked: boolean;
  /** 保存被拒的理由。 */
  error: string;
  channels: FanChannel[];
  profiles: FanProfile[];
  sources: FanProfileSource[];
}

const TEMP_MIN = 30;
// 上限必须跟着 sidecar 走：FanProfiles.cs 的 Normalize 允许 -20…120，显卡热点的方案本来就有
// 110/120 两个点。这里写 100 的话，只要在弹窗里碰一下那两个点的温度，方案就被悄悄夹成 100。
const TEMP_MAX = 120;
const POINT_MIN = 2;
const POINT_MAX = 12;

function clamp(value: number, lo: number, hi: number) {
  if (!Number.isFinite(value)) return lo;
  return Math.min(hi, Math.max(lo, Math.round(value)));
}

/** 一个数字格：标签 / 右对齐数字 / 单位后缀 / 打开即全选。响应区五格共用。 */
function NumField({
  label,
  value,
  unit,
  max,
  field,
  disabled,
  onChange,
}: {
  label: string;
  value: number;
  unit: string;
  max: number;
  field: string;
  disabled: boolean;
  onChange: (next: number) => void;
}) {
  return (
    <label className="min-w-0">
      <span className="mb-1 block whitespace-nowrap text-callout text-secondary">{label}</span>
      <div className="relative">
        <input
          className="input w-full pr-6 text-right font-medium tabular-nums"
          inputMode="numeric"
          value={value}
          disabled={disabled}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) =>
            onChange(clamp(Number(event.target.value.replace(/[^\d]/g, "")), 0, max))
          }
          data-fan-field={field}
        />
        <span className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 text-footnote text-secondary">
          {unit}
        </span>
      </div>
    </label>
  );
}

/** 通道显示名：有别名就「别名（Fan #1）」，没有就是原名。原文永远保留兜底。 */
function channelLabel(channel: FanChannel) {
  return channel.alias ? `${channel.alias}（${channel.name}）` : channel.name;
}

/**
 * 新建 / 编辑方案的弹窗。
 *
 * 以前这套字段是直接铺在磁贴流里的一列控件：名称、通道、方式、温度源、折点、迟滞全挤在同一列，
 * 曲线形态一展开就把整片磁贴顶下去，四K 屏上两边的空白比内容还多。现在收进弹窗，左栏只排表单、
 * 右栏常驻一张会跟着改的预览图——改哪个点，图上立刻看得见。
 *
 * 关窗规则是用户定的：**只有右上角 × 能关**。点遮罩不关、Esc 不关，免得编辑到一半手一滑就没了；
 * 真有未保存的改动时，× 也要再问一句才真的丢掉。
 */
export function FanProfileDialog({
  draft,
  onChange,
  onSwitchKind,
  onSave,
  onClose,
  busy,
  locked,
  error,
  channels,
  profiles,
  sources,
}: FanProfileDialogProps) {
  const { t } = useTranslation();
  const [sourceOpen, setSourceOpen] = useState(false);
  const [sourceQuery, setSourceQuery] = useState("");
  const [confirmClose, setConfirmClose] = useState(false);
  // 折点表与右栏预览的共同焦点：只记「第几行」，图与表各自照这个下标高亮，谁都不改几何。
  const [activePoint, setActivePoint] = useState<number | null>(null);
  // 打开那一刻的 draft 就是「原样」。之后任何字段动了都算有改动。
  const baseline = useRef(JSON.stringify(draft));
  const dirty = JSON.stringify(draft) !== baseline.current;

  const buckets = useMemo(
    () =>
      buildSourceGroups(sources, sourceQuery, {
        group: (group: SourceGroup) => t(`monitor.fan.sourceGroup.${group}`),
        recent: t("monitor.fan.sourceRecent"),
        name: (source) => friendlySourceName(source, t),
      }),
    [sources, sourceQuery, t],
  );

  const sourceNow = sources.find((s) => s.id === draft.source);
  const sourceLabel = draft.source
    ? friendlySourceName(sourceNow ?? { id: draft.source }, t)
    : t("monitor.fan.fieldSource");
  const single = draft.kind === "static";

  /**
   * 通道按硬件分组（批 AM）。
   *
   * 以前板型串写在每行副行里，五路就是五遍 `MSI MAG Z390 TOMAHAWK (MS-7B18) / Nuvoton NCT6797D`；
   * 真正会变的只有「谁在占着这一路」。板型提到分组标题写一次，副行只留占用者，没有占用者就不占行。
   */
  const ownerOf = (heldBy?: string | null) => {
    if (!heldBy) return "";
    const id = heldBy.split(":")[1] ?? heldBy;
    const hit = profiles.find((p) => p.id === id);
    return hit?.name || id;
  };

  const channelGroups = useMemo(() => {
    const rank = (kind: string) => (kind === "Motherboard" ? 0 : kind.startsWith("Gpu") ? 1 : 2);
    const map = new Map<string, FanChannel[]>();
    channels.forEach((channel) => {
      const key = channel.kind || "Other";
      const list = map.get(key);
      if (list) list.push(channel);
      else map.set(key, [channel]);
    });
    return Array.from(map.entries())
      .sort((a, b) => rank(a[0]) - rank(b[0]))
      .map(([kind, list]) => {
        const hardware = list[0]?.hardware ?? "";
        const tail = hardware.split(" / ").pop() ?? "";
        // 同组被占用的通道若都归同一份方案，这句在组标题说一次就够。
        // 逐行重复同一串，和以前逐行重复板型是同一个毛病——只是把长串换成了短串。
        const held = list.map((channel) => ownerOf(channel.heldBy)).filter(Boolean);
        const uniq = Array.from(new Set(held));
        const sharedOwner = uniq.length === 1 ? uniq[0] : "";
        return { kind, title: tail || hardware || kind, hardware, list, sharedOwner, heldCount: held.length };
      });
  }, [channels, profiles]);

  const toggleTarget = (id: string) => {
    if (locked || busy) return;
    if (single) {
      onChange({ ...draft, targets: [id] });
      return;
    }
    const has = draft.targets.includes(id);
    onChange({
      ...draft,
      targets: has ? draft.targets.filter((x) => x !== id) : [...draft.targets, id],
    });
  };

  const pickSource = (id: string) => {
    rememberSourceId(id);
    onChange({ ...draft, source: id });
    setSourceOpen(false);
    setSourceQuery("");
  };

  const setPoint = (index: number, slot: 0 | 1, raw: string) => {
    const digits = raw.replace(/[^\d]/g, "");
    const next = [...draft.points] as [number, number][];
    const row = [...next[index]] as [number, number];
    row[slot] = digits === "" ? (slot === 0 ? TEMP_MIN : 0) : Number(digits);
    row[0] = clamp(row[0], TEMP_MIN, TEMP_MAX);
    row[1] = clamp(row[1], 0, 100);
    next[index] = row;
    onChange({ ...draft, points: next });
  };

  /** 图上拖点 / 方向键微调：只改目标下标那两个数字，其余折点、顺序、轴域都不碰。 */
  const dragPoint = (index: number, temp: number, percent: number) => {
    if (locked || busy) return;
    const next = [...draft.points] as [number, number][];
    if (!next[index]) return;
    next[index] = [clamp(temp, TEMP_MIN, TEMP_MAX), clamp(percent, 0, 100)];
    onChange({ ...draft, points: next });
  };

  const addPoint = () => {
    if (draft.points.length >= POINT_MAX) return;
    const sorted = [...draft.points].sort((a, b) => a[0] - b[0]);
    const last = sorted[sorted.length - 1] ?? [TEMP_MIN, 0];
    const temp = clamp(Math.min(TEMP_MAX, last[0] + 5), TEMP_MIN, TEMP_MAX);
    const percent = clamp(Math.min(100, last[1] + 10), 0, 100);
    onChange({ ...draft, points: [...draft.points, [temp, percent]] });
  };

  const removePoint = (index: number) => {
    if (draft.points.length <= POINT_MIN) return;
    onChange({ ...draft, points: draft.points.filter((_, i) => i !== index) });
  };

  const sorted = [...draft.points].sort((a, b) => a[0] - b[0]);
  const tempRange = sorted.length
    ? `${Math.round(sorted[0][0])}–${Math.round(sorted[sorted.length - 1][0])}`
    : "";
  const pctValues = sorted.map(([, p]) => Math.round(p));
  const pctRange = pctValues.length
    ? `${Math.min(...pctValues)}–${Math.max(...pctValues)}`
    : "";

  const requestClose = () => {
    if (busy) return;
    if (dirty) {
      setConfirmClose(true);
      return;
    }
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-6"
      data-fan-dialog="1"
      // 点遮罩不关：这里故意不挂 onClick。
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={draft.editing ? t("monitor.fan.formEdit") : t("monitor.fan.formCreate")}
        className="flex h-[min(760px,calc(100vh-24px))] w-[min(1040px,96vw)] flex-col overflow-hidden rounded-xl border border-border bg-surface shadow-2xl"
      >
        {/* 头 */}
        <div className="flex items-start justify-between gap-4 border-b border-border px-5 py-3">
          <div className="min-w-0">
            <div className="text-[17px] font-semibold leading-6 text-primary">
              {draft.editing ? t("monitor.fan.formEdit") : t("monitor.fan.formCreate")}
            </div>
            <div className="mt-0.5 text-footnote text-secondary">
              {draft.editing ? t("monitor.fan.formSubtitleEdit") : t("monitor.fan.formSubtitle")}
            </div>
          </div>
          <button
            type="button"
            aria-label={t("monitor.fan.dialogClose")}
            title={t("monitor.fan.dialogClose")}
            disabled={busy}
            onClick={requestClose}
            className="-mr-1 -mt-1 grid h-8 w-8 shrink-0 place-items-center rounded-lg text-tertiary transition-colors hover:bg-inset hover:text-primary disabled:opacity-40"
            data-fan-dialog-close="1"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {confirmClose ? (
          <div
            className="flex items-center gap-3 border-b border-l-[3px] border-border border-l-warning bg-warning/25 py-2 pl-4 pr-5"
            data-fan-dialog-confirm="1"
          >
            <AlertTriangle className="h-4 w-4 shrink-0 text-warning" />
            <span className="min-w-0 flex-1 text-footnote text-warning">
              {t("monitor.fan.dialogDirty")}
            </span>
            {/* 主行动是「别误关」：留在编辑里做成主按钮，扔掉改成中性次按钮。 */}
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={onClose}
              data-fan-cancel="1"
            >
              {t("monitor.fan.dialogDiscard")}
            </button>
            <button
              type="button"
              className="btn btn-accent btn-sm"
              onClick={() => setConfirmClose(false)}
            >
              {t("monitor.fan.dialogKeep")}
            </button>
          </div>
        ) : null}

        {/* 体：左栏 360 只说「谁来管、管什么」，右栏是曲线工作区（图 / 点条 / 响应）。 */}
        <div className="grid min-h-0 flex-1 grid-cols-[360px_minmax(0,1fr)]">
          <div className="min-h-0 overflow-y-auto px-5 py-4">
            {/* 名称 + 方式：竖排。并排时名称只分到半栏，稍长的方案名一进来就被截。 */}
            <label className="block min-w-0">
              <span className="mb-1.5 block text-callout font-medium text-secondary">
                {t("monitor.fan.stepName")}
              </span>
              <input
                className="input w-full"
                value={draft.name}
                disabled={locked || busy}
                onChange={(event) => onChange({ ...draft, name: event.target.value })}
                data-fan-field="name"
              />
            </label>
            <div className="mt-3">
              <span className="mb-1.5 block text-callout font-medium text-secondary">
                {t("monitor.fan.stepKind")}
              </span>
              <div className="seg flex w-full">
                {(["static", "curve"] as const).map((kind) => (
                  <button
                    key={kind}
                    type="button"
                    className={`seg-item flex-1 ${draft.kind === kind ? "seg-item-on" : ""}`}
                    disabled={locked || busy}
                    onClick={() => onSwitchKind(kind)}
                    data-fan-field-kind={kind}
                  >
                    {kind === "static" ? t("monitor.fan.kindStatic") : t("monitor.fan.kindCurve")}
                  </button>
                ))}
              </div>
            </div>

            {/* 通道：板型做分组标题只写一次，行内只说「谁占着这一路」。 */}
            <div className="mt-4">
              <div className="mb-1.5 flex items-baseline justify-between gap-2">
                <span className="text-callout font-medium text-secondary">{t("monitor.fan.stepChannels")}</span>
                <span className="text-footnote text-tertiary">
                  {single ? t("monitor.fan.stepChannelsStatic") : t("monitor.fan.stepChannelsCurve")}
                </span>
              </div>
              <div className="relative">
              <div
                className="overflow-y-auto rounded-lg border border-border bg-surface"
                style={{ maxHeight: "min(300px, 34vh)" }}
              >
                {channels.length === 0 ? (
                  <div className="px-3 py-3 text-caption text-tertiary">{t("monitor.fan.noTarget")}</div>
                ) : (
                  channelGroups.map((group) => (
                    <div key={group.kind} data-fan-channel-group={group.kind}>
                      <div
                        className="sticky top-0 z-[1] flex items-center justify-between gap-2 border-b border-border bg-inset px-3 py-1.5 text-footnote text-secondary"
                        title={group.hardware}
                        data-fan-channel-group-title={group.kind}
                      >
                        <span className="min-w-0 truncate">{group.title}</span>
                        {group.sharedOwner ? (
                          <span
                            className="shrink-0 truncate"
                            title={t("monitor.fan.takeoverHint", { owner: group.sharedOwner })}
                            data-fan-channel-group-owner={group.kind}
                          >
                            {t("monitor.fan.groupHeld", { n: group.heldCount, owner: group.sharedOwner })}
                          </span>
                        ) : null}
                      </div>
                      {group.list.map((channel) => {
                        const on = draft.targets.includes(channel.id);
                        // 组标题已经说过「本组 N 路归谁」时，行内不再重复同串。
                        const owner = on || group.sharedOwner ? "" : ownerOf(channel.heldBy);
                        return (
                          <label
                            key={channel.id}
                            className={`flex min-h-[46px] cursor-pointer items-center gap-3 border-b border-border px-3 py-2 ${
                              on ? "bg-accent/10" : "hover:bg-inset"
                            }`}
                            data-fan-field-target={channel.id}
                            title={`${channel.hardware}${channel.id ? ` · ${channel.id}` : ""}`}
                          >
                            <input
                              type={single ? "radio" : "checkbox"}
                              name={single ? "fan-target-static" : undefined}
                              className="h-4 w-4 shrink-0 accent-accent"
                              checked={on}
                              disabled={locked || busy}
                              onChange={() => toggleTarget(channel.id)}
                            />
                            <span className="min-w-0 flex-1">
                              <span className="block truncate text-body text-primary">
                                {channelLabel(channel)}
                              </span>
                              {/* 副行只在有人占着时说占用者：板型已经在分组标题里，不必每行重复。 */}
                              {owner ? (
                                <span
                                  className="block truncate text-footnote text-tertiary"
                                  data-fan-channel-owner={channel.id}
                                >
                                  {t("monitor.fan.takeoverHint", { owner })}
                                </span>
                              ) : null}
                            </span>
                            <span className="shrink-0 tabular-nums text-footnote text-secondary">
                              {channel.fanRpm != null
                                ? `${Math.round(channel.fanRpm)} RPM`
                                : channel.fanRpmKnown === false
                                  ? t("monitor.fan.rpmNoSensor")
                                  : t("monitor.fan.rpmDash")}
                            </span>
                          </label>
                        );
                      })}
                    </div>
                  ))
                )}
              </div>
              {/* 300px 截断时末行只露半截，看着像坏了：底部盖一层渐隐，说明还能往下滚。 */}
              <div className="pointer-events-none absolute inset-x-px bottom-px h-5 rounded-b-lg bg-gradient-to-t from-surface to-transparent" />
              </div>
            </div>

            {/* 定速 */}
            {single ? (
              <div className="mt-4" data-fan-static="1">
                <span className="mb-1.5 block text-callout font-medium text-secondary">
                  {t("monitor.fan.staticPercent")}
                </span>
                <div className="flex items-center gap-2">
                  <div className="relative w-24">
                    <input
                      className="input w-full pr-7 text-right tabular-nums"
                      inputMode="numeric"
                      value={draft.percent}
                      disabled={locked || busy}
                      onFocus={(event) => event.currentTarget.select()}
                      onChange={(event) =>
                        onChange({
                          ...draft,
                          percent: clamp(Number(event.target.value.replace(/[^\d]/g, "")), 0, 100),
                        })
                      }
                    />
                    <span className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 text-footnote text-secondary">
                      %
                    </span>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    {[0, 20, 40, 60, 80, 100].map((preset) => (
                      <button
                        key={preset}
                        type="button"
                        className={`rounded-md border px-2.5 py-1.5 text-footnote tabular-nums transition-colors ${
                          draft.percent === preset
                            ? "border-accent bg-accent/10 text-primary"
                            : "border-border text-secondary hover:bg-inset"
                        }`}
                        disabled={locked || busy}
                        onClick={() => onChange({ ...draft, percent: preset })}
                      >
                        {preset}%
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            ) : null}

            {/* 曲线 */}
            {!single ? (
              <div className="mt-4" data-fan-curve="1">
                <span className="mb-1.5 block text-callout font-medium text-secondary">
                  {t("monitor.fan.fieldSource")}
                </span>
                <button
                  type="button"
                  className="flex w-full items-center gap-2 rounded-lg border border-border bg-inset px-3 py-2 text-left transition-colors hover:border-border-strong"
                  disabled={locked || busy}
                  onClick={() => {
                    setSourceOpen((open) => !open);
                    setSourceQuery("");
                  }}
                  data-fan-source-btn="1"
                  data-fan-source-open={sourceOpen ? "1" : "0"}
                  data-fan-source-label={sourceLabel}
                  title={sourceNow ? sourceNow.id : draft.source || undefined}
                >
                  <span className="min-w-0 flex-1 truncate text-body text-primary">
                    {sourceLabel}
                  </span>
                  {sourceNow ? (
                    <span className="shrink-0 tabular-nums text-body text-secondary">
                      {Math.round(sourceNow.value)} °C
                    </span>
                  ) : null}
                  <ChevronDown
                    className={`h-4 w-4 shrink-0 text-tertiary transition-transform ${sourceOpen ? "rotate-180" : ""}`}
                  />
                </button>

                {sourceOpen ? (
                  <div
                    className="mt-2 overflow-hidden rounded-lg border border-border bg-surface"
                    data-fan-source-panel="1"
                  >
                    <div className="flex items-center gap-2 border-b border-border px-3 py-2">
                      <Search className="h-3.5 w-3.5 shrink-0 text-tertiary" />
                      <input
                        className="w-full bg-transparent text-body text-primary outline-none placeholder:text-tertiary"
                        placeholder={t("monitor.fan.sourceSearch")}
                        value={sourceQuery}
                        onChange={(event) => setSourceQuery(event.target.value)}
                        onKeyDown={(event) => {
                          if (event.key === "Enter" && buckets.matched[0]) {
                            pickSource(buckets.matched[0].id);
                          }
                          // Esc 只收这块面板，不关整个弹窗。
                          if (event.key === "Escape") {
                            setSourceOpen(false);
                            setSourceQuery("");
                          }
                        }}
                        data-fan-source-search="1"
                      />
                    </div>
                    <div className="max-h-[196px] overflow-y-auto py-1">
                      {buckets.groups.length === 0 ? (
                        <div className="px-3 py-2 text-caption text-tertiary">
                          {t("monitor.fan.sourceEmpty")}
                        </div>
                      ) : (
                        buckets.groups.map((group) => (
                          <div key={group.key} data-fan-source-group={group.key}>
                            <div className="px-3 pb-0.5 pt-1.5 text-footnote text-secondary">
                              {group.label}
                            </div>
                            {group.items.map((item) => (
                              <button
                                key={item.id}
                                type="button"
                                className={`flex w-full items-center gap-2 px-3 py-1.5 text-left hover:bg-inset ${
                                  item.id === draft.source ? "bg-accent/10" : ""
                                }`}
                                onClick={() => pickSource(item.id)}
                                data-fan-source-option={item.id}
                                data-fan-source-label={friendlySourceName(item, t)}
                                title={item.id}
                              >
                                <span className="min-w-0 flex-1 truncate text-body text-primary">
                                  {friendlySourceName(item, t)}
                                </span>
                                <span className="shrink-0 tabular-nums text-footnote text-secondary">
                                  {Math.round(item.value)} °C
                                </span>
                                {item.id === draft.source ? (
                                  <Check className="h-3.5 w-3.5 shrink-0 text-accent" />
                                ) : null}
                              </button>
                            ))}
                          </div>
                        ))
                      )}
                    </div>
                  </div>
                ) : null}

              </div>
            ) : null}
          </div>

          {/*
            右栏：曲线工作区（批 AM）。
            改之前折点表在左栏、图在右栏 336 宽里只占 303，改一个点要横跨两栏看结果。
            现在图、点、响应在同一列自上而下：图铺满容器宽 → 点条三列（每点单行，最多露出两行）
            → 响应五格一行 → 写到吸底。左栏只留「谁来管、管什么」。
          */}
          <div className="flex min-h-0 flex-col overflow-y-auto border-l border-border bg-surface px-5 py-2.5">
            {single ? (
              <>
                <div className="flex shrink-0 items-baseline justify-between gap-2">
                  <span className="text-callout font-medium text-secondary">
                    {t("monitor.fan.preview")}
                  </span>
                  <span className="text-footnote text-tertiary">{t("monitor.fan.kindStatic")}</span>
                </div>
                <div className="flex flex-1 flex-col justify-center">
                  <div className="mt-2 flex items-baseline gap-1">
                    <span className="text-[44px] font-semibold leading-none tabular-nums text-primary">
                      {draft.percent}
                    </span>
                    <span className="text-title-2 text-tertiary">%</span>
                  </div>
                  <TrackPreview percent={draft.percent} flush />
                </div>
              </>
            ) : (
              <>
                <div className="flex shrink-0 items-center gap-3" data-fan-curve-head="1">
                  <span className="shrink-0 text-body font-semibold text-primary">
                    {t("monitor.fan.fieldPoints")}
                  </span>
                  <span className="min-w-0 flex-1 truncate tabular-nums text-footnote text-secondary">
                    {t("monitor.fan.previewRange", { min: tempRange, lo: pctRange })}
                  </span>
                  <button
                    type="button"
                    className="flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-border bg-surface px-3 text-callout font-medium text-primary transition-colors hover:bg-inset disabled:opacity-40"
                    disabled={locked || busy || draft.points.length >= POINT_MAX}
                    onClick={addPoint}
                    data-fan-addpoint="1"
                  >
                    <Plus className="h-4 w-4" />
                    {t("monitor.fan.addPoint")}
                  </button>
                </div>

                {/* 图吃满右栏剩余高度（批 CG7/CG9）：点条压成两行后，余高全部交给图，
                    不再把余高留给「响应」和底部摘要之间的一片空底板。 */}
                <div className="mt-1 min-h-[188px] flex-1" data-fan-curve-stage="1">
                  <CurvePreview
                    points={draft.points}
                    flush
                    fill
                    height={196}
                    activeIndex={activePoint}
                    onHoverPoint={setActivePoint}
                    // 服务没起来 / 正在保存时不给拖：图能看，改不了。
                    draggable={!locked && !busy}
                    onPointDrag={dragPoint}
                    tempFloor={TEMP_MIN}
                  />
                </div>

                {/* 拖点提示（批 BO）：5.4.3 重排右栏时把这行删了，key 留在语言包里没人引用，
                    图上明明能拖却没有任何一处说出来。只在真能拖时出现——服务没起来 / 正在
                    保存时给这行等于骗人。 */}
                {!locked && !busy ? (
                  <p className="mt-0.5 shrink-0 text-callout text-secondary" data-fan-drag-hint="1">
                    {t("monitor.fan.curveDragHint")}
                  </p>
                ) : null}

                {/* 点条（批 CG9）：每个点压成一行，三列排布，区域最多露两行（36×2 + 6 = 78px），
                    超出内部滚动。省下的高度交给上方曲线图。每个点内按固定列宽对齐：
                    序号 14 / 温度输入 / 箭头 12 / 占比输入 / 删除 32，两个输入同宽、数字同右缘。 */}
                <div
                  className="mt-1 grid max-h-[78px] shrink-0 grid-cols-3 content-start gap-1.5 overflow-y-auto pr-0.5"
                  data-fan-points-strip="1"
                >
                  {draft.points.map(([temp, percent], index) => (
                    <div
                      key={index}
                      className={`grid min-w-0 grid-cols-[14px_minmax(0,1fr)_12px_minmax(0,1fr)_32px] items-center gap-1 rounded-lg border px-1 py-px transition-colors ${
                        activePoint === index ? "border-accent bg-accent/10" : "border-border bg-surface"
                      }`}
                      data-fan-point={index}
                      data-fan-point-row={index}
                      data-fan-point-active={activePoint === index ? "1" : "0"}
                      onMouseEnter={() => setActivePoint(index)}
                      onMouseLeave={() => setActivePoint(null)}
                      // 键盘走到这一格也算「指着它」：Tab 进输入框与鼠标悬停等价。
                      onFocusCapture={() => setActivePoint(index)}
                      onBlurCapture={() => setActivePoint(null)}
                    >
                      <span className="text-center text-footnote font-medium tabular-nums text-secondary">
                        {index + 1}
                      </span>
                      <div className="relative min-w-0">
                        <input
                          className="input h-8 w-full pl-0.5 pr-5 text-right text-body font-medium tabular-nums"
                          inputMode="numeric"
                          value={temp}
                          disabled={locked || busy}
                          onFocus={(event) => event.currentTarget.select()}
                          onChange={(event) => setPoint(index, 0, event.target.value)}
                          aria-label={t("monitor.fan.pointTemp")}
                        />
                        <span className="pointer-events-none absolute right-1 top-1/2 w-3.5 -translate-y-1/2 text-center text-footnote text-secondary">
                          °C
                        </span>
                      </div>
                      <ArrowRight className="h-3 w-3 shrink-0 text-secondary" />
                      <div className="relative min-w-0">
                        <input
                          className="input h-8 w-full pl-0.5 pr-5 text-right text-body font-medium tabular-nums"
                          inputMode="numeric"
                          value={percent}
                          disabled={locked || busy}
                          onFocus={(event) => event.currentTarget.select()}
                          onChange={(event) => setPoint(index, 1, event.target.value)}
                          aria-label={t("monitor.fan.pointPercent")}
                        />
                        <span className="pointer-events-none absolute right-1 top-1/2 w-3.5 -translate-y-1/2 text-center text-footnote text-secondary">
                          %
                        </span>
                      </div>
                      <button
                        type="button"
                        className="grid h-8 w-8 shrink-0 place-items-center rounded text-secondary transition-colors hover:bg-danger/10 hover:text-danger disabled:opacity-30"
                        disabled={locked || busy || draft.points.length <= POINT_MIN}
                        onClick={() => removePoint(index)}
                        aria-label={t("monitor.fan.delete")}
                        data-fan-removepoint={index}
                      >
                        <Trash2 className="h-4 w-4" />
                      </button>
                    </div>
                  ))}
                </div>

                {/* 响应：标题行左侧「响应」、右侧整句说明；下面五格等宽，标签 13px、输入 36px。 */}
                <div className="mt-1 shrink-0" data-fan-response="1">
                  <div className="mb-1 flex items-baseline justify-between gap-3">
                    <span className="shrink-0 text-body font-semibold text-primary">
                      {t("monitor.fan.fieldResponse")}
                    </span>
                    <span
                      className="min-w-0 truncate text-callout text-secondary"
                      title={t("monitor.fan.responseHint")}
                    >
                      {t("monitor.fan.responseHint")}
                    </span>
                  </div>
                  <div className="grid grid-cols-5 gap-2">
                    <NumField
                      label={t("monitor.fan.fieldHysteresis")}
                      value={draft.hysteresisPercent}
                      unit="%"
                      max={20}
                      field="hysteresis"
                      disabled={locked || busy}
                      onChange={(next) => onChange({ ...draft, hysteresisPercent: next })}
                    />
                    <NumField
                      label={t("monitor.fan.fieldDelay")}
                      value={draft.startDelaySec}
                      unit="s"
                      max={600}
                      field="delay"
                      disabled={locked || busy}
                      onChange={(next) => onChange({ ...draft, startDelaySec: next })}
                    />
                    <NumField
                      label={t("monitor.fan.fieldStep")}
                      value={draft.stepPercent}
                      unit="%"
                      max={100}
                      field="step"
                      disabled={locked || busy}
                      onChange={(next) => onChange({ ...draft, stepPercent: next })}
                    />
                    <NumField
                      label={t("monitor.fan.fieldStart")}
                      value={draft.startPercent}
                      unit="%"
                      max={100}
                      field="start"
                      disabled={locked || busy}
                      onChange={(next) => onChange({ ...draft, startPercent: next })}
                    />
                    <NumField
                      label={t("monitor.fan.fieldStop")}
                      value={draft.stopPercent}
                      unit="%"
                      max={100}
                      field="stop"
                      disabled={locked || busy}
                      onChange={(next) => onChange({ ...draft, stopPercent: next })}
                    />
                  </div>
                </div>
              </>
            )}

            {/* 紧跟「响应」之后留 8px 再起分隔线；余高已被上面的图吃掉，摘要不再靠 mt-auto 垫底。 */}
            {(() => {
              const targetNames = draft.targets.map((id) => {
                const hit = channels.find((c) => c.id === id);
                return hit ? channelLabel(hit) : id;
              });
              const targetSummary = targetNames.join("、");
              return (
                <div
                  className="mt-1.5 shrink-0 border-t border-border pt-1.5 text-callout"
                  data-fan-targets-summary="1"
                >
                  <div className="flex items-baseline gap-2">
                    <span className="shrink-0 font-medium text-secondary">
                      {t("monitor.fan.previewTargets", { n: draft.targets.length })}
                    </span>
                    <span
                      className={`min-w-0 flex-1 line-clamp-2 leading-5 ${
                        targetSummary ? "text-primary" : "text-tertiary"
                      }`}
                      title={targetSummary || undefined}
                    >
                      {targetSummary || t("monitor.fan.noTarget")}
                    </span>
                  </div>
                </div>
              );
            })()}
          </div>
        </div>

        {/* 底 */}
        <div className="flex items-center gap-3 border-t border-border px-5 py-2.5">
          <div
            className="min-h-[18px] min-w-0 flex-1 text-footnote text-danger"
            data-fan-dialog-error="1"
          >
            {error}
          </div>
          <button
            type="button"
            className="btn btn-accent btn-sm"
            disabled={locked || busy || draft.targets.length === 0}
            onClick={onSave}
            data-fan-save="1"
          >
            {busy ? t("monitor.fan.saving") : t("monitor.fan.save")}
          </button>
        </div>
      </div>
    </div>
  );
}

export default FanProfileDialog;
