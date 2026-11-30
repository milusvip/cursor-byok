import { useState } from "react";
import { api } from "../../shared/api";
import { Button } from "../../shared/ui/Button";
import { TextInput } from "../../shared/ui/FormControls";
import { TitledCard } from "../../shared/ui/TitledCard";
import { useMessage } from "../../shared/ui/message";
import { appStore, useAppStore } from "../../shared/store/appStore";
import styles from "./CursorEnvironmentCard.module.scss";

function errorText(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CursorEnvironmentCard() {
  const { cursorHarness, cursorBusy } = useAppStore();
  const message = useMessage();
  const [acting, setActing] = useState(false);
  const [editing, setEditing] = useState(false);
  const [pathDraft, setPathDraft] = useState("");

  const running = cursorHarness?.cursor_running ?? false;
  const path = cursorHarness?.cursor_path?.trim() || null;
  const version = cursorHarness?.cursor_version?.trim() || null;

  const runAction = async (kind: "launch" | "restart") => {
    setActing(true);
    try {
      const status = kind === "launch"
        ? await appStore.launchCursor()
        : await appStore.restartCursor();
      if (status) message(kind === "launch" ? t("已启动 Cursor") : t("已重启 Cursor"));
      else message(appStore.getSnapshot().error || (kind === "launch" ? t("启动 Cursor 失败") : t("重启 Cursor 失败")));
    } finally {
      setActing(false);
    }
  };

  const copyPath = async () => {
    if (!path) return;
    try {
      await api.copyCursorText(path);
      message(t("安装位置已复制"));
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const beginEdit = () => {
    setPathDraft(path ?? "");
    setEditing(true);
  };

  const savePath = async () => {
    const next = pathDraft.trim();
    if (!next) return;
    setActing(true);
    try {
      const status = await appStore.setCursorPath(next);
      if (status) {
        message(t("安装位置已更新"));
        setEditing(false);
      } else {
        message(appStore.getSnapshot().error || t("更新安装位置失败"));
      }
    } finally {
      setActing(false);
    }
  };

  const busy = cursorBusy || acting;
  const action = (
    <div className={styles.headerActions}>
      <span className={styles.status} data-running={running ? "true" : "false"}>
        <span className={styles.dot} />
        {running ? t("运行中") : t("未运行")}
      </span>
      <Button
        size="small"
        variant="primary"
        disabled={busy || (!running && !path)}
        onClick={() => void runAction(running ? "restart" : "launch")}
      >
        {busy ? t("启动中…") : running ? t("重启 Cursor") : t("启动 Cursor")}
      </Button>
    </div>
  );

  return (
    <TitledCard title={t("Cursor 环境")} action={action}>
      <div className={styles.content}>
        <div className={styles.row}>
          <span className={styles.label}>{t("版本")}</span>
          <span className={styles.value}>{version || t("未检测到")}</span>
        </div>
        <div className={styles.row}>
          <span className={styles.label}>{t("安装位置")}</span>
          {editing ? (
            <div className={styles.editRow}>
              <TextInput
                value={pathDraft}
                aria-label={t("安装位置")}
                placeholder={t("例如 D:\\Program Files\\cursor\\Cursor.exe")}
                onChange={(event) => setPathDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") void savePath();
                  if (event.key === "Escape") setEditing(false);
                }}
              />
              <Button size="small" disabled={busy} onClick={() => setEditing(false)}>{t("取消")}</Button>
              <Button variant="primary" size="small" disabled={busy || !pathDraft.trim()} onClick={() => void savePath()}>{t("保存")}</Button>
            </div>
          ) : (
            <div className={styles.pathRow}>
              <span className={styles.path} title={path ?? undefined}>{path || t("未检测到")}</span>
              {path && <button type="button" className={styles.linkButton} onClick={() => void copyPath()}>{t("复制路径")}</button>}
              <button type="button" className={styles.linkButton} onClick={beginEdit}>{t("更改路径")}</button>
            </div>
          )}
        </div>
      </div>
    </TitledCard>
  );
}
