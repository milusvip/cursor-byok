import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type LogContentView, type LogDirectoryView } from "../../shared/api";
import { PageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { Button } from "../../shared/ui/Button";
import { ConfirmDialog } from "../../shared/ui/ConfirmDialog";
import controls from "../../shared/ui/Controls.module.scss";
import { TextInput } from "../../shared/ui/FormControls";
import { Icon } from "../../shared/ui/Icon";
import { Select } from "../../shared/ui/Select";
import { TooltipTrigger } from "../../shared/ui/TooltipTrigger";
import { refreshIcon, trashIcon } from "../../shared/ui/icons";
import { useMessage } from "../../shared/ui/message";
import styles from "./LogsPage.module.scss";

const LOG_REFRESH_INTERVAL_MS = 3_000;

function formatBytes(value: number) {
  if (value < 1024) return `${value} B`;
  if (value < 1024 * 1024) return `${(value / 1024).toFixed(1)} KB`;
  return `${(value / (1024 * 1024)).toFixed(2)} MB`;
}

export function LogsPage() {
  const message = useMessage();
  const viewer = useRef<HTMLPreElement>(null);
  const [directory, setDirectory] = useState<LogDirectoryView | null>(null);
  const [selected, setSelected] = useState("");
  const [query, setQuery] = useState("");
  const [draftQuery, setDraftQuery] = useState("");
  const [content, setContent] = useState<LogContentView | null>(null);
  const [loading, setLoading] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [confirmClear, setConfirmClear] = useState(false);
  const stickToBottom = useRef(true);

  const report = useCallback((cause: unknown) => {
    message(cause instanceof Error ? cause.message : String(cause));
  }, [message]);

  const loadDirectory = useCallback(async (preferred?: string) => {
    const next = await api.logs();
    setDirectory(next);
    setSelected((current) => {
      const target = preferred || current;
      if (target && next.files.some((file) => file.name === target)) return target;
      return next.files[0]?.name ?? "";
    });
    return next;
  }, []);

  const loadContent = useCallback(async (name: string, search: string, options?: { silent?: boolean }) => {
    if (!name) {
      setContent(null);
      return;
    }
    if (!options?.silent) setLoading(true);
    try {
      const next = await api.logContent(name, search);
      setContent(next);
    } finally {
      if (!options?.silent) setLoading(false);
    }
  }, []);

  const refresh = useCallback(async (options?: { silent?: boolean }) => {
    try {
      const next = await loadDirectory(selected);
      const name = (selected && next.files.some((file) => file.name === selected))
        ? selected
        : (next.files[0]?.name ?? "");
      await loadContent(name, query, options);
    } catch (cause) {
      report(cause);
    }
  }, [loadContent, loadDirectory, query, report, selected]);

  useEffect(() => {
    let disposed = false;
    void (async () => {
      try {
        if (disposed) return;
        await refresh();
      } catch (cause) {
        if (!disposed) report(cause);
      }
    })();
    return () => { disposed = true; };
  }, []);

  useEffect(() => {
    if (!selected) return;
    void loadContent(selected, query).catch(report);
  }, [loadContent, query, report, selected]);

  useEffect(() => {
    let disposed = false;
    const tick = () => {
      if (disposed || document.visibilityState !== "visible") return;
      void refresh({ silent: true });
    };
    const timer = window.setInterval(tick, LOG_REFRESH_INTERVAL_MS);
    window.addEventListener("focus", tick);
    document.addEventListener("visibilitychange", tick);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", tick);
      document.removeEventListener("visibilitychange", tick);
    };
  }, [refresh]);

  useEffect(() => {
    if (!stickToBottom.current || !viewer.current) return;
    viewer.current.scrollTop = viewer.current.scrollHeight;
  }, [content?.content]);

  const fileOptions = useMemo(
    () => (directory?.files ?? []).map((file) => ({
      value: file.name,
      label: `${file.name} (${formatBytes(file.size_bytes)})`,
    })),
    [directory],
  );

  const statusText = useMemo(() => {
    if (!content) return t("暂无日志");
    const parts = [formatBytes(content.size_bytes)];
    if (content.truncated) parts.push(t("仅显示末尾"));
    if (content.matched_lines != null) parts.push(t("匹配 {count} 行", { count: content.matched_lines }));
    return parts.join(" · ");
  }, [content]);

  const copyLogs = async () => {
    const text = content?.content ?? "";
    if (!text) {
      message(t("没有可复制的内容"));
      return;
    }
    try {
      await api.copyCursorText(text);
      message(t("已复制到剪贴板"));
    } catch {
      try {
        await navigator.clipboard.writeText(text);
        message(t("已复制到剪贴板"));
      } catch (cause) {
        report(cause);
      }
    }
  };

  const copyPath = async () => {
    const text = directory?.directory ?? "";
    if (!text) return;
    try {
      await api.copyCursorText(text);
      message(t("已复制日志目录路径"));
    } catch {
      try {
        await navigator.clipboard.writeText(text);
        message(t("已复制日志目录路径"));
      } catch (cause) {
        report(cause);
      }
    }
  };

  const openDirectory = async () => {
    try {
      await api.openLogDirectory();
    } catch (cause) {
      report(cause);
    }
  };

  const clearSelected = async () => {
    if (!selected) return;
    try {
      setClearing(true);
      const next = await api.clearLogs([selected]);
      setDirectory(next);
      setConfirmClear(false);
      message(t("日志已清除"));
      await loadContent(selected, query);
    } catch (cause) {
      report(cause);
    } finally {
      setClearing(false);
    }
  };

  const applySearch = () => setQuery(draftQuery.trim());

  const contentPane = <div className={styles.page}>
    <div className={styles.toolbar}>
      <div className={styles.filePicker}>
        <Select
          value={selected}
          options={fileOptions}
          ariaLabel={t("日志文件")}
          disabled={!fileOptions.length}
          onChange={setSelected}
        />
      </div>
      <form
        className={styles.search}
        onSubmit={(event) => {
          event.preventDefault();
          applySearch();
        }}
      >
        <TextInput
          value={draftQuery}
          placeholder={t("搜索 Request ID / 关键字")}
          onChange={(event) => setDraftQuery(event.target.value)}
        />
        <Button type="submit" size="small">{t("查找")}</Button>
        {query && <Button type="button" size="small" onClick={() => { setDraftQuery(""); setQuery(""); }}>{t("清除搜索")}</Button>}
        <TooltipTrigger label={t("刷新")}>
          <button className={controls.iconButton} aria-label={t("刷新")} disabled={loading} onClick={() => void refresh()}>
            <Icon className={loading ? controls.spin : ""} icon={refreshIcon} size="1.1em" />
          </button>
        </TooltipTrigger>
      </form>
    </div>
    <div className={styles.meta}>
      <button type="button" className={styles.pathButton} title={directory?.directory} onClick={() => void copyPath()}>
        {directory?.directory || "-"}
      </button>
      <span>{statusText}</span>
    </div>
    <pre
      ref={viewer}
      className={styles.viewer}
      onScroll={(event) => {
        const node = event.currentTarget;
        stickToBottom.current = node.scrollTop + node.clientHeight >= node.scrollHeight - 24;
      }}
    >{loading && !content ? t("加载中…") : (content?.content || t("暂无日志内容"))}</pre>
  </div>;

  return <>
    <PageActions>
      <Button size="small" onClick={() => void copyLogs()}>{t("复制")}</Button>
      <Button size="small" onClick={() => void openDirectory()}>{t("打开目录")}</Button>
      <TooltipTrigger label={t("清除当前日志")}>
        <button
          className={controls.iconButton}
          aria-label={t("清除当前日志")}
          disabled={!selected || clearing}
          onClick={() => setConfirmClear(true)}
        >
          <Icon icon={trashIcon} size="1.1em" />
        </button>
      </TooltipTrigger>
    </PageActions>
    <PageContent
      fixed
      title={t("日志")}
      contentClassName={styles.pageContent}
      sections={[{ key: "logs", estimatedHeight: 720, content: contentPane }]}
    />
    <ConfirmDialog
      id="clear-log-dialog"
      open={confirmClear}
      title={t("清除日志")}
      busy={clearing}
      confirmLabel={t("清除")}
      onCancel={() => setConfirmClear(false)}
      onConfirm={() => void clearSelected()}
    >
      <p>{t("将清空当前选中的日志文件内容，此操作不可恢复。")}</p>
      <p className={styles.confirmName}>{selected}</p>
    </ConfirmDialog>
  </>;
}
