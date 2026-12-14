import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { FolderOpen, Pencil, Trash2 } from 'lucide-react';
import { bridgeRequest } from '../hooks/useBridge';
import { isLocalLaunch, launchStorageKey, matchLaunch, type LocalLaunch } from './localLaunch';

interface Props {
  items: LocalLaunch[];
  onChange: (items: LocalLaunch[]) => void;
  onClose: () => void;
}

const empty = { name: '', keyword: '', path: '' };

export function LocalLaunchModal({ items, onChange, onClose }: Props) {
  const { t } = useTranslation();
  const [editing, setEditing] = useState<LocalLaunch | null>(null);
  const [draft, setDraft] = useState(empty);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const duplicate = matchLaunch(items, draft.keyword);
  const conflict = duplicate && duplicate !== editing;

  function edit(item: LocalLaunch | null) {
    setEditing(item);
    setDraft(item ?? empty);
    setError('');
  }

  function persist(next: LocalLaunch[]) {
    try {
      localStorage.setItem(launchStorageKey, JSON.stringify(next));
    } catch {
      setError(t('common.saveFailed'));
      return false;
    }
    onChange(next);
    return true;
  }

  async function browse() {
    setBusy(true);
    setError('');
    try {
      const path = await bridgeRequest<string | null>('search.browseLaunchTarget');
      if (!path) return;
      const name = path.split('\\').pop()?.replace(/\.(exe|lnk)$/i, '') ?? '';
      setDraft(prev => ({ ...prev, name: prev.name || name, path }));
    } catch {
      setError(t('search.launchPickFailed'));
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="search-modal-overlay">
      <form className="search-pinned-modal-card" role="dialog" aria-modal="true"
        aria-label={t('search.localLaunch')}
        onSubmit={event => {
          event.preventDefault();
          if (busy || conflict || !isLocalLaunch(draft)) return;
          const entry = { ...draft, name: draft.name.trim(), keyword: draft.keyword.trim() };
          const next = editing ? items.map(item => item === editing ? entry : item) : [...items, entry];
          if (persist(next)) onClose();
        }}>
        <div className="search-rename-header">
          <div className="search-rename-title">{t('search.localLaunch')}</div>
        </div>
        <div className="search-pinned-modal-body" style={{ overflowY: 'auto', maxHeight: '60vh' }}>
          {items.map(item => (
            <div className="search-pinned-folder-row" key={item.keyword}>
              <span title={item.path} style={{ flex: 1, overflowWrap: 'anywhere' }}>
                <code>{item.keyword}</code> · {item.name}
              </span>
              <button type="button" className="search-pinned-icon-btn" disabled={busy}
                aria-label={t('common.edit')} onClick={() => edit(item)}><Pencil size={14} /></button>
              <button type="button" className="search-pinned-icon-btn" disabled={busy}
                aria-label={t('common.delete')} onClick={() => {
                  if (persist(items.filter(other => other !== item)) && editing === item) edit(null);
                }}><Trash2 size={14} /></button>
            </div>
          ))}
          <div className="search-pinned-folder-row">
            <input className="search-pinned-input" readOnly value={draft.path} title={draft.path}
              aria-label=".exe / .lnk" placeholder=".exe / .lnk" />
            <button type="button" className="search-pinned-browse-btn" disabled={busy}
              aria-label={t('search.pinnedBrowseFolder')} onClick={browse}><FolderOpen size={15} /></button>
          </div>
          <label className="search-pinned-field">
            <span className="search-pinned-field-label">{t('search.pinnedNameLabel')}</span>
            <input className="search-pinned-input" required value={draft.name}
              onChange={event => setDraft({ ...draft, name: event.target.value })} />
          </label>
          <label className="search-pinned-field">
            <span className="search-pinned-field-label">{t('search.launchKeyword')}</span>
            <input className="search-pinned-input" required value={draft.keyword}
              onChange={event => setDraft({ ...draft, keyword: event.target.value })} />
          </label>
          {(conflict || error) && <div role="alert">{conflict ? t('search.launchConflict') : error}</div>}
        </div>
        <div className="search-rename-footer">
          <button type="button" className="search-rename-btn search-rename-btn--cancel"
            onClick={onClose}>{t('common.cancel')}</button>
          <button type="submit" className="search-rename-btn search-rename-btn--confirm"
            disabled={busy || conflict || !isLocalLaunch(draft)}>{editing ? t('common.save') : t('common.add')}</button>
        </div>
      </form>
    </div>
  );
}
