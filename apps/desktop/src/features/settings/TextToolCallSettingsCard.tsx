import { useEffect, useState } from "react";
import type { TextToolCallSettings } from "../../shared/api";
import { api } from "../../shared/api";
import { Switch } from "../../shared/ui/Switch";
import { TitledCard } from "../../shared/ui/TitledCard";
import { useMessage } from "../../shared/ui/message";
import styles from "./TextToolCallSettingsCard.module.scss";

export function TextToolCallSettingsCard() {
  const message = useMessage();
  const [settings, setSettings] = useState<TextToolCallSettings | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    let disposed = false;
    void api.textToolCallSettings()
      .then((next) => { if (!disposed) setSettings(next); })
      .catch(() => {});
    return () => { disposed = true; };
  }, []);

  const toggle = async (enabled: boolean) => {
    const previous = settings;
    setSettings({ enabled });
    try {
      setSaving(true);
      const saved = await api.setTextToolCallSettings({ enabled });
      setSettings(saved);
      message(t("文本工具调用设置已保存"));
    } catch (cause) {
      setSettings(previous);
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSaving(false);
    }
  };

  return <TitledCard title={t("文本工具调用")}>
    <div className={styles.content}>
      <div className={styles.row}>
        <div className={styles.description}>
          <strong>{t("识别文本里的工具调用")}</strong>
          <small>{t("中转站把工具调用当文本下发时，自动还原并继续执行。")}</small>
        </div>
        <Switch
          checked={settings?.enabled ?? true}
          disabled={!settings || saving}
          label={t("识别文本里的工具调用")}
          onChange={(next) => void toggle(next)}
        />
      </div>
    </div>
  </TitledCard>;
}
