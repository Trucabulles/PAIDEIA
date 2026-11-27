import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { useI18n } from "../../../i18n/react";
import styles from "./VideoActivity.module.css";
import { TrashIcon } from "../../authoring/TrashIcon";
import {
  parseVtt,
  parseVttTimestamp,
  serializeVtt,
  createInsertedVttCue,
  type VttDocument
} from "./vtt";

type VttSubtitleEditorProps = {
  fileName: string;
  initialVttContent?: string | null;
  onClose: () => void;
  onSave: (file: File) => Promise<void> | void;
  originalSubtitleSrc?: string | null;
  spellcheckLanguage: string;
  subtitleSrc?: string | null;
  videoSrc: string | null;
};

type ValidationState = {
  errors: Record<string, string>;
  overlaps: number[];
};

function validateDocument(document: VttDocument): ValidationState {
  const errors: Record<string, string> = {};
  const overlaps: number[] = [];
  document.cues.forEach((cue, index) => {
    const start = parseVttTimestamp(cue.start);
    const end = parseVttTimestamp(cue.end);
    if (start === null || end === null) {
      errors[cue.id] = "INVALID_TIME";
      return;
    }
    if (end <= start) {
      errors[cue.id] = "INVALID_RANGE";
    }
    if (index > 0) {
      const previousEnd = parseVttTimestamp(document.cues[index - 1].end);
      if (previousEnd !== null && start < previousEnd) {
        overlaps.push(index);
      }
    }
  });
  return { errors, overlaps };
}

export function VttSubtitleEditor({
  fileName,
  initialVttContent,
  onClose,
  onSave,
  originalSubtitleSrc,
  spellcheckLanguage,
  subtitleSrc,
  videoSrc
}: VttSubtitleEditorProps) {
  const { t } = useI18n();
  const [original, setOriginal] = useState<VttDocument | null>(null);
  const [draft, setDraft] = useState<VttDocument | null>(null);
  const [loadError, setLoadError] = useState("");
  const [previewSubtitleSrc, setPreviewSubtitleSrc] = useState("");
  const [saving, setSaving] = useState(false);
  const [deleteCueId, setDeleteCueId] = useState<string | null>(null);
  const deleteCancelRef = useRef<HTMLButtonElement | null>(null);
  const deleteTriggerRef = useRef<HTMLButtonElement | null>(null);
  const editorRef = useRef<HTMLElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const textRefs = useRef(new Map<string, HTMLTextAreaElement>());
  const pendingFocusRef = useRef<string | null>(null);
  const deleteCueIndex = draft?.cues.findIndex(cue => cue.id === deleteCueId) ?? -1;
  const deleteCue = deleteCueIndex >= 0 ? draft?.cues[deleteCueIndex] : null;

  useEffect(() => {
    if (!deleteCueId) return;
    editorRef.current?.setAttribute("inert", "");
    deleteCancelRef.current?.focus();
    function dismiss(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        setDeleteCueId(null);
      }
    }
    document.addEventListener("keydown", dismiss, true);
    return () => {
      document.removeEventListener("keydown", dismiss, true);
      editorRef.current?.removeAttribute("inert");
      deleteTriggerRef.current?.focus({ preventScroll: true });
    };
  }, [deleteCueId]);

  useEffect(() => {
    const id = pendingFocusRef.current;
    if (!id) return;
    const field = textRefs.current.get(id);
    if (field) {
      field.focus({ preventScroll: true });
      field.closest("article")?.scrollIntoView({ block: "nearest" });
      pendingFocusRef.current = null;
    }
  }, [draft]);

  useEffect(() => {
    let cancelled = false;
    if (initialVttContent) {
      try {
        const generated = parseVtt(initialVttContent);
        setOriginal(generated);
        setDraft(generated);
        setLoadError("");
      } catch {
        setLoadError(t("video.subtitleEditorInvalidFile", undefined, "Le fichier WebVTT ne peut pas être édité."));
      }
      return () => {
        cancelled = true;
      };
    }
    if (!subtitleSrc) {
      setLoadError(t("video.subtitleEditorInvalidFile", undefined, "Le fichier WebVTT ne peut pas être édité."));
      return () => {
        cancelled = true;
      };
    }
    void Promise.all([subtitleSrc, originalSubtitleSrc ?? subtitleSrc].map((source) => fetch(source)
      .then((response) => {
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`);
        }
        return response.text();
      })
      .then((content) => parseVtt(content))))
      .then(([currentVersion, importedVersion]) => {
        if (!cancelled) {
          setOriginal(importedVersion);
          setDraft(currentVersion);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setLoadError(t("video.subtitleEditorInvalidFile", undefined, "Le fichier WebVTT ne peut pas être édité."));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [initialVttContent, originalSubtitleSrc, subtitleSrc, t]);

  useEffect(() => {
    if (!draft) {
      setPreviewSubtitleSrc("");
      return;
    }
    const objectUrl = URL.createObjectURL(new Blob([serializeVtt(draft)], { type: "text/vtt;charset=utf-8" }));
    setPreviewSubtitleSrc(objectUrl);
    return () => URL.revokeObjectURL(objectUrl);
  }, [draft]);

  const validation = useMemo(() => draft ? validateDocument(draft) : { errors: {}, overlaps: [] }, [draft]);
  const hasErrors = Object.keys(validation.errors).length > 0;

  function updateCue(id: string, patch: Partial<NonNullable<typeof draft>["cues"][number]>) {
    setDraft((current) => current ? {
      ...current,
      cues: current.cues.map((cue) => cue.id === id ? { ...cue, ...patch } : cue)
    } : current);
  }

  function previewCue(start: string) {
    const video = videoRef.current;
    const milliseconds = parseVttTimestamp(start);
    if (!video || milliseconds === null) return;
    video.currentTime = milliseconds / 1000;
    void video.play();
  }

  function insertCue(index: number) {
    if (!draft || saving) return;
    const seconds = videoRef.current?.duration;
    const duration = seconds !== undefined && Number.isFinite(seconds) ? Math.round(seconds * 1000) : undefined;
    const cue = createInsertedVttCue(draft.cues, index, duration);
    pendingFocusRef.current = cue.id;
    setDraft({ ...draft, cues: [...draft.cues.slice(0, index), cue, ...draft.cues.slice(index)] });
  }

  function insertionControl(index: number) {
    const label = `${t("video.addSubtitleSegment", undefined, "Ajouter un segment")} · ${index + 1}`;
    return (
      <div className={styles.subtitleCueInsertion}>
        <button aria-label={label} title={label} disabled={saving} type="button" onClick={() => insertCue(index)}>
          <svg aria-hidden="true" viewBox="0 0 24 24"><path d="M12 6v12M6 12h12" /></svg>
        </button>
      </div>
    );
  }

  function confirmDeleteCue() {
    if (!draft || !deleteCue) return;
    const remaining = draft.cues.filter(cue => cue.id !== deleteCue.id);
    pendingFocusRef.current = remaining[Math.min(deleteCueIndex, remaining.length - 1)]?.id ?? null;
    setDraft({ ...draft, cues: remaining });
    setDeleteCueId(null);
  }

  async function save() {
    if (!draft || hasErrors) return;
    setSaving(true);
    try {
      const safeName = fileName.toLowerCase().endsWith(".vtt") ? fileName : `${fileName || "subtitles"}.vtt`;
      await onSave(new File([serializeVtt(draft)], safeName, { type: "text/vtt;charset=utf-8" }));
      onClose();
    } finally {
      setSaving(false);
    }
  }

  return (
    <>
    <div className="paideia-modal-backdrop" onClick={onClose} role="presentation">
      <section
        ref={editorRef}
        aria-labelledby="video-vtt-editor-title"
        aria-modal="true"
        className={`paideia-modal ${styles.subtitleEditorDialog}`}
        onClick={(event) => event.stopPropagation()}
        role="dialog"
      >
        <header className={styles.subtitleEditorHeader}>
          <div>
            <p className="modal-kicker">{t("video.subtitleEditorKicker", undefined, "Sous-titres WebVTT")}</p>
            <h2 id="video-vtt-editor-title">{t("video.editSubtitles", undefined, "Éditer les sous-titres")}</h2>
          </div>
          <button aria-label={t("common.close", undefined, "Fermer")} className="ghost-icon-button" onClick={onClose} type="button">×</button>
        </header>

        {videoSrc ? (
          <video
            className={styles.subtitleEditorVideo}
            controls
            onLoadedMetadata={(event) => {
              const track = event.currentTarget.textTracks[0];
              if (track) track.mode = "showing";
            }}
            preload="metadata"
            ref={videoRef}
            src={videoSrc}
          >
            {previewSubtitleSrc ? (
              <track
                default
                key={previewSubtitleSrc}
                kind="captions"
                label={t("video.frenchCaptions", undefined, "Sous-titres français")}
                onLoad={(event) => {
                  event.currentTarget.track.mode = "showing";
                }}
                src={previewSubtitleSrc}
                srcLang="fr"
              />
            ) : null}
          </video>
        ) : null}
        <main className={styles.subtitleEditorBody}>
          {loadError ? <p className={styles.subtitleEditorError} role="alert">{loadError}</p> : null}
          {!draft && !loadError ? <p role="status">{t("pdf.loading", undefined, "Chargement")}</p> : null}

          {draft ? (
            <>
            {validation.overlaps.length > 0 ? (
              <p className={styles.subtitleEditorWarning} role="status">
                {t("video.subtitleEditorOverlapWarning", undefined, "Certains segments se chevauchent. Vérifiez leur chronologie avant l’enregistrement.")}
              </p>
            ) : null}
            <div className={styles.subtitleCueList}>
              {insertionControl(0)}
              {draft.cues.map((cue, index) => {
                const error = validation.errors[cue.id];
                return (
                  <Fragment key={cue.id}>
                  <article className={styles.subtitleCueCard}>
                    <header className={styles.subtitleCueHeader}>
                      <strong>{t("video.subtitleSegment", { index: index + 1 }, "Segment {index}")}</strong>
                      <div className={styles.subtitleCueActions}>
                        <button className="ghost-pill" onClick={() => previewCue(cue.start)} type="button">{t("video.previewSubtitleSegment", undefined, "Lire")}</button>
                        <button
                          aria-label={t("video.deleteSubtitleSegment", { index: index + 1 })}
                          title={t("video.deleteSubtitleSegment", { index: index + 1 })}
                          className="danger-pill compact compact-delete-button"
                          disabled={saving}
                          onClick={(event) => { deleteTriggerRef.current = event.currentTarget; setDeleteCueId(cue.id); }}
                          type="button"
                        ><TrashIcon /></button>
                      </div>
                    </header>
                    <div className={styles.subtitleTimingRow}>
                      <label>
                        <span>{t("video.subtitleStart", undefined, "Début")}</span>
                        <input aria-invalid={Boolean(error)} onChange={(event) => updateCue(cue.id, { start: event.target.value })} value={cue.start} />
                      </label>
                      <label>
                        <span>{t("video.subtitleEnd", undefined, "Fin")}</span>
                        <input aria-invalid={Boolean(error)} onChange={(event) => updateCue(cue.id, { end: event.target.value })} value={cue.end} />
                      </label>
                    </div>
                    {error ? (
                      <p className={styles.subtitleEditorError} role="alert">
                        {error === "INVALID_RANGE"
                          ? t("video.subtitleEditorInvalidRange", undefined, "La fin doit être postérieure au début.")
                          : t("video.subtitleEditorInvalidTime", undefined, "Utilisez le format 00:00:00.000.")}
                      </p>
                    ) : null}
                    <label className={styles.subtitleTextField}>
                      <span>{t("video.subtitleText", undefined, "Texte")}</span>
                      <textarea
                        autoCorrect="off"
                        lang={spellcheckLanguage}
                        onChange={(event) => updateCue(cue.id, { text: event.target.value })}
                        rows={3}
                        ref={(element) => {
                          if (element) textRefs.current.set(cue.id, element);
                          else textRefs.current.delete(cue.id);
                        }}
                        spellCheck
                        value={cue.text}
                      />
                    </label>
                  </article>
                  {insertionControl(index + 1)}
                  </Fragment>
                );
              })}
            </div>
            </>
          ) : null}
        </main>

        <footer className={`modal-actions ${styles.subtitleEditorFooter}`}>
          <button className="ghost-pill" disabled={!original || saving} onClick={() => setDraft(original)} type="button">
            {t("video.restoreLoadedSubtitles", undefined, "Restaurer la version chargée")}
          </button>
          <button className="ghost-pill" disabled={saving} onClick={onClose} type="button">{t("common.cancel", undefined, "Annuler")}</button>
          <button className="primary-pill" disabled={!draft || hasErrors || saving} onClick={() => void save()} type="button">
            {saving ? t("common.saving", undefined, "Enregistrement…") : t("common.save", undefined, "Enregistrer")}
          </button>
        </footer>
      </section>
    </div>
    {deleteCue ? (
      <div className="paideia-modal-backdrop" role="presentation" onClick={() => setDeleteCueId(null)}>
        <section aria-labelledby="subtitle-delete-title" aria-describedby="subtitle-delete-help" aria-modal="true" className="paideia-modal" role="dialog" onClick={(event) => event.stopPropagation()}>
          <h2 id="subtitle-delete-title">{t("dialog.delete.confirm", undefined, "Confirmer la suppression")}</h2>
          <p id="subtitle-delete-help">{t("video.deleteSubtitleSegment", { index: deleteCueIndex + 1 })} ?</p>
          <p className={styles.subtitleDeleteExcerpt}>{deleteCue.text}</p>
          <div className="modal-actions">
            <button ref={deleteCancelRef} className="ghost-pill" type="button" onClick={() => setDeleteCueId(null)}>{t("common.cancel", undefined, "Annuler")}</button>
            <button className="danger-pill" type="button" onClick={confirmDeleteCue}>{t("common.delete", undefined, "Supprimer")}</button>
          </div>
        </section>
      </div>
    ) : null}
    </>
  );
}
