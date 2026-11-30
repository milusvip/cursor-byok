import { useEffect, useState } from "react";
import type { RunDisconnectSettings } from "../../shared/api";
import { api } from "../../shared/api";
import { Button } from "../../shared/ui/Button";
import { TextInput } from "../../shared/ui/FormControls";
import { TitledCard } from "../../shared/ui/TitledCard";
import { useMessage } from "../../shared/ui/message";
import styles from "./RunDisconnectSettingsCard.module.scss";

const DEFAULT_GRACE_SECONDS = 15;

function clampGrace(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_GRACE_SECONDS;
  return Math.min(120, Math.max(0, Math.round(value)));
}

export function RunDisconnectSettingsCard() {
  const message = useMessage();
  const [settings, setSettings] = useState<RunDisconnectSettings | null>(null);
  const [graceInput, setGraceInput] = useState(String(DEFAULT_GRACE_SECONDS));
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let disposed = false;
    void api.runDisconnectSettings()
      .then((next) => {
        if (disposed) return;
        setSettings(next);
        setGraceInput(String(next.grace_seconds));
      })
      .catch(() => {});
    return () => { disposed = true; };
  }, []);

  const save = async () => {
    try {
      const grace = clampGrace(Number(graceInput));
      setSaving(true);
      const saved = await api.setRunDisconnectSettings({ grace_seconds: grace });
      setSettings(saved);
      setGraceInput(String(saved.grace_seconds));
      setEditing(false);
      message(t("断开宽限设置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSaving(false);
    }
  };

  const action = editing ? (
    <div className={styles.actionGroup}>
      <Button size="small" disabled={saving} onClick={() => { if (settings) setGraceInput(String(settings.grace_seconds)); setEditing(false); }}>{t("取消")}</Button>
      <Button variant="primary" size="small" disabled={saving} onClick={() => void save()}>{saving ? t("保存中…") : t("保存")}</Button>
    </div>
  ) : (
    <button type="button" className={styles.headerAction} disabled={!settings} onClick={() => setEditing(true)}>{t("编辑")}</button>
  );

  return <TitledCard title={t("断开宽限")} action={action}>
    <div className={styles.content}>
      {editing ? <>
        <div className={styles.row}>
          <div className={styles.description}>
            <strong>{t("宽限秒数")}</strong>
            <small>{t("断开后请求最多再存活几秒；0 为立即取消，范围 0-120。")}</small>
          </div>
          <div className={styles.control}><TextInput
            value={graceInput}
            inputMode="numeric"
            placeholder={String(DEFAULT_GRACE_SECONDS)}
            aria-label={t("宽限秒数")}
            onChange={(event) => setGraceInput(event.target.value.replace(/[^\d]/g, ""))}
            onKeyDown={(event) => { if (event.key === "Enter") void save(); }}
          /></div>
        </div>
      </> : <>
        <div className={styles.row}>
          <div className={styles.description}>
            <strong>{t("宽限秒数")}</strong>
            <small>{t("断开后请求最多再存活几秒；0 为立即取消。")}</small>
          </div>
          <span className={styles.value}>{settings ? t("{seconds} 秒", { seconds: settings.grace_seconds }) : t("加载中…")}</span>
        </div>
      </>}
    </div>
  </TitledCard>;
}
