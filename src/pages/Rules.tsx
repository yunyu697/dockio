import { useCallback, useEffect, useState } from "react";
import {
  Trash2,
  Database,
  ImageIcon,
  FolderX,
  HardDrive,
  Plus,
  Pencil,
  X,
  ListChecks,
  Bell,
  Zap,
  type LucideIcon,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/PageHeader";
import { Switch } from "@/components/Switch";
import {
  AUTO_EXEC_RULE_TARGETS,
  formatBytes,
  type RuleConfig,
} from "@/bridge/tauri";
import { useAppStore } from "@/stores/app.store";

const TARGET_META: Record<string, { icon: LucideIcon; labelKey: string }> = {
  recycle_bin: { icon: Trash2, labelKey: "rules.ruleBin" },
  search_index: { icon: Database, labelKey: "rules.ruleIndex" },
  thumbnail_cache: { icon: ImageIcon, labelKey: "rules.ruleThumb" },
  temp_files: { icon: FolderX, labelKey: "rules.ruleTemp" },
};

const TARGET_KEYS = Object.keys(TARGET_META);

/**
 * Targets the scheduler can actually act on in the background. Everything else
 * is threshold-alert only: the UI must not offer "auto execute" for them, or a
 * rule silently fires and does nothing.
 */
const AUTO_EXEC_TARGETS = new Set<string>(AUTO_EXEC_RULE_TARGETS);

function canAutoExecute(target: string): boolean {
  return AUTO_EXEC_TARGETS.has(target);
}

type SizeUnit = "MB" | "GB";
const MB = 1024 * 1024;
const GB = 1024 * MB;

interface RuleDraft {
  target: string;
  thresholdValue: string;
  unit: SizeUnit;
  action: string;
}

function bytesToDraft(bytes: number | null): { value: string; unit: SizeUnit } {
  if (bytes == null || bytes <= 0) return { value: "", unit: "GB" };
  if (bytes >= GB) return { value: trimNum(bytes / GB), unit: "GB" };
  return { value: trimNum(bytes / MB), unit: "MB" };
}

function trimNum(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}

function draftToBytes(value: string, unit: SizeUnit): number | null {
  const n = parseFloat(value);
  if (!Number.isFinite(n) || n <= 0) return null;
  return Math.round(n * (unit === "GB" ? GB : MB));
}

function thresholdText(rule: RuleConfig): string {
  if (rule.threshold_bytes != null) return `> ${formatBytes(rule.threshold_bytes)}`;
  if (rule.schedule) return rule.schedule;
  return "—";
}

const DEFAULT_DRAFT: RuleDraft = {
  target: "recycle_bin",
  thresholdValue: "1",
  unit: "GB",
  action: "notify_only",
};

export function Rules() {
  const { t } = useTranslation();
  const settings = useAppStore((s) => s.settings);
  const loaded = useAppStore((s) => s.loaded);
  const hydrate = useAppStore((s) => s.hydrate);
  const updateRules = useAppStore((s) => s.updateRules);

  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState<RuleDraft>(DEFAULT_DRAFT);
  const [creating, setCreating] = useState(false);
  const [createDraft, setCreateDraft] = useState<RuleDraft>(DEFAULT_DRAFT);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  useEffect(() => {
    if (!loaded) void hydrate();
  }, [loaded, hydrate]);

  const persistRules = useCallback(
    async (rules: RuleConfig[]) => {
      setBusy(true);
      try {
        await updateRules(rules);
        setError(null);
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },
    [updateRules],
  );

  const rules = settings?.rules ?? [];

  // Normalise rules persisted by older builds: a target without a background
  // action must not stay on "auto execute", otherwise it fires and does nothing.
  useEffect(() => {
    if (!loaded) return;
    const stale = rules.filter(
      (r) => r.action !== "notify_only" && !canAutoExecute(r.target),
    );
    if (stale.length === 0) return;
    void updateRules(
      rules.map((r) =>
        canAutoExecute(r.target) ? r : { ...r, action: "notify_only" },
      ),
    );
  }, [loaded, rules, updateRules]);

  const toggleRule = (ruleId: string) => {
    void persistRules(
      rules.map((r) => (r.id === ruleId ? { ...r, enabled: !r.enabled } : r)),
    );
  };

  const startEdit = (rule: RuleConfig) => {
    const { value, unit } = bytesToDraft(rule.threshold_bytes);
    setDraft({
      target: rule.target,
      thresholdValue: value,
      unit,
      action: rule.action,
    });
    setEditingId(rule.id);
    setCreating(false);
  };

  const saveEdit = (ruleId: string) => {
    const bytes = draftToBytes(draft.thresholdValue, draft.unit);
    if (bytes == null) {
      setError(t("rules.invalidThreshold"));
      return;
    }
    void persistRules(
      rules.map((r) =>
        r.id === ruleId
          ? {
              ...r,
              target: draft.target,
              threshold_bytes: bytes,
              schedule: null,
              action: draft.action,
            }
          : r,
      ),
    );
    setEditingId(null);
  };

  const startCreate = () => {
    setCreateDraft(DEFAULT_DRAFT);
    setCreating(true);
    setEditingId(null);
  };

  const saveCreate = () => {
    const bytes = draftToBytes(createDraft.thresholdValue, createDraft.unit);
    if (bytes == null) {
      setError(t("rules.invalidThreshold"));
      return;
    }
    const rule: RuleConfig = {
      id: `rule-${Date.now()}`,
      enabled: true,
      target: createDraft.target,
      threshold_bytes: bytes,
      schedule: null,
      action: createDraft.action,
    };
    void persistRules([...rules, rule]);
    setCreating(false);
  };

  const removeRule = (ruleId: string) => {
    void persistRules(rules.filter((r) => r.id !== ruleId));
  };

  const renderForm = (
    d: RuleDraft,
    setD: (d: RuleDraft) => void,
    onSave: () => void,
    onCancel: () => void,
  ) => {
    const autoAllowed = canAutoExecute(d.target);
    return (
    <div className="flex flex-wrap items-center gap-3">
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.target")}
        <select
          className="input"
          value={d.target}
          onChange={(e) => {
            const target = e.target.value;
            setD({
              ...d,
              target,
              action: canAutoExecute(target) ? d.action : "notify_only",
            });
          }}
          disabled={busy}
        >
          {TARGET_KEYS.map((key) => (
            <option key={key} value={key}>
              {t(TARGET_META[key].labelKey)}
            </option>
          ))}
        </select>
      </label>
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.threshold")}
        <input
          type="number"
          min="0"
          step="0.1"
          className="input w-24"
          value={d.thresholdValue}
          onChange={(e) => setD({ ...d, thresholdValue: e.target.value })}
          disabled={busy}
        />
        <select
          className="input"
          value={d.unit}
          onChange={(e) => setD({ ...d, unit: e.target.value as SizeUnit })}
          disabled={busy}
        >
          <option value="MB">MB</option>
          <option value="GB">GB</option>
        </select>
      </label>
      <label className="flex items-center gap-2 text-footnote text-secondary">
        {t("rules.action")}
        <select
          className="input"
          value={d.action}
          onChange={(e) => setD({ ...d, action: e.target.value })}
          disabled={busy || !autoAllowed}
          title={autoAllowed ? undefined : t("rules.autoUnsupported")}
        >
          <option value="auto_execute" disabled={!autoAllowed}>
            {t("rules.autoExecute")}
          </option>
          <option value="notify_only">{t("rules.notifyOnly")}</option>
        </select>
      </label>
      <div className="flex gap-2">
        <button className="btn-accent" onClick={onSave} disabled={busy}>
          {t("rules.save")}
        </button>
        <button className="btn-secondary" onClick={onCancel} disabled={busy}>
          {t("rules.cancel")}
        </button>
      </div>
      {!autoAllowed && (
        <p className="w-full text-caption text-tertiary">
          {t("rules.autoUnsupported")}
        </p>
      )}
      {d.action === "auto_execute" && d.target === "recycle_bin" && (
        <p className="w-full text-caption text-warning">
          {t("rules.autoBinWarning")}
        </p>
      )}
    </div>
    );
  };

  return (
    <div>
      <PageHeader
        title={t("rules.title")}
        subtitle={t("rules.subtitle")}
        action={
          <button className="btn-accent" onClick={startCreate} disabled={busy}>
            <Plus className="h-4 w-4" /> {t("rules.newRule")}
          </button>
        }
      />

      <div className="mb-4 grid grid-cols-3 gap-4">
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-blue tile-sm">
            <ListChecks className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiTotal")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">{rules.length}</div>
          </div>
        </div>
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-green tile-sm">
            <Zap className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiAuto")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">
              {rules.filter((r) => r.enabled && r.action === "auto_execute" && canAutoExecute(r.target)).length}
            </div>
          </div>
        </div>
        <div className="card flex items-center gap-3.5">
          <div className="tile tile-violet tile-sm">
            <Bell className="h-4 w-4" />
          </div>
          <div>
            <div className="text-caption text-tertiary">{t("rules.kpiNotify")}</div>
            <div className="text-[24px] font-semibold leading-8 text-primary">
              {rules.filter((r) => r.action === "notify_only" || !canAutoExecute(r.target)).length}
            </div>
          </div>
        </div>
      </div>

      <div className="space-y-3">
        {creating && (
          <div className="card">
            {renderForm(
              createDraft,
              setCreateDraft,
              saveCreate,
              () => setCreating(false),
            )}
          </div>
        )}

        {rules.map((rule) => {
          const meta = TARGET_META[rule.target] ?? {
            icon: HardDrive,
            labelKey: rule.target,
          };
          const Icon = meta.icon;
          const isEditing = editingId === rule.id;
          return (
            <div key={rule.id} className="card space-y-3">
              {isEditing ? (
                renderForm(draft, setDraft, () => saveEdit(rule.id), () => setEditingId(null))
              ) : (
                <div className="flex items-center gap-4">
                  <div className="tile tile-blue tile-sm">
                    <Icon className="h-4 w-4" />
                  </div>
                  <div className="w-56">
                    <div className="text-subhead text-primary">{t(meta.labelKey)}</div>
                  </div>
                  <div className="flex-1 text-footnote text-secondary">{thresholdText(rule)}</div>
                  <span className="badge">
                    {t(
                      rule.action === "notify_only" || !canAutoExecute(rule.target)
                        ? "rules.notifyOnly"
                        : "rules.autoExecute",
                    )}
                  </span>
                  <button
                    className="btn-ghost !px-2.5"
                    onClick={() => startEdit(rule)}
                    disabled={busy}
                    title={t("rules.edit")}
                  >
                    <Pencil className="h-4 w-4" />
                  </button>
                  {confirmDeleteId === rule.id ? (
                    <div className="flex items-center gap-1.5">
                      <button
                        className="btn-danger btn-sm"
                        onClick={() => {
                          setConfirmDeleteId(null);
                          removeRule(rule.id);
                        }}
                        disabled={busy}
                      >
                        {t("rules.deleteConfirm")}
                      </button>
                      <button
                        className="btn-ghost btn-sm"
                        onClick={() => setConfirmDeleteId(null)}
                        disabled={busy}
                      >
                        {t("rules.cancel")}
                      </button>
                    </div>
                  ) : (
                    <button
                      className="btn-danger !px-2.5"
                      onClick={() => setConfirmDeleteId(rule.id)}
                      disabled={busy}
                      title={t("rules.delete")}
                    >
                      <Trash2 className="h-4 w-4" />
                    </button>
                  )}
                  <Switch
                    checked={rule.enabled}
                    onChange={() => toggleRule(rule.id)}
                    disabled={busy}
                    label={t("rules.enabled")}
                  />
                </div>
              )}
            </div>
          );
        })}

        {!rules.length && !creating && (
          <div className="card flex flex-col items-center gap-2 py-10 text-center">
            <ListChecks className="h-6 w-6 text-tertiary" />
            <div className="text-footnote text-tertiary">{t("rules.emptyRule")}</div>
          </div>
        )}
      </div>

      {error && (
        <div className="mt-3 flex items-center gap-2 text-footnote text-danger">
          <X className="h-3.5 w-3.5" /> {error}
        </div>
      )}
    </div>
  );
}
