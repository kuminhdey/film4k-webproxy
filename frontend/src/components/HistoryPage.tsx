import React, { useState, useEffect, useRef } from 'react';
import { History, Play, Trash2, ArrowLeft, Clock } from 'lucide-react';
import { getHistory, removeHistoryItem, clearHistory, getImageUrl } from '../utils';
import { HistoryItem } from '../types';

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

interface HistoryPageProps {
  onWatch: (slug: string, epSlug?: string) => void;
  onBack: () => void;
}

export const HistoryPage: React.FC<HistoryPageProps> = ({
  onWatch,
  onBack,
}) => {
  const [history, setHistory] = useState<HistoryItem[]>([]);
  const [showConfirmClear, setShowConfirmClear] = useState(false);
  const confirmDialogRef = useRef<HTMLDialogElement | null>(null);

  const loadHistory = () => {
    setHistory(getHistory());
  };

  useEffect(() => {
    loadHistory();
  }, []);

  useEffect(() => {
    if (!showConfirmClear) return;
    const dialog = confirmDialogRef.current;
    dialog?.showModal();
    const focusables = dialog?.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR);
    if (focusables && focusables.length > 0 && dialog && !dialog.contains(document.activeElement)) {
      focusables[0].focus();
    }
    return () => {
      if (dialog?.open) dialog.close();
    };
  }, [showConfirmClear]);

  const handleDialogKeyDown = (e: React.KeyboardEvent<HTMLDialogElement>) => {
    if (e.key !== 'Tab' || !confirmDialogRef.current) return;
    const focusables = Array.from(
      confirmDialogRef.current.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)
    ).filter((el) => el.offsetParent !== null);
    if (focusables.length === 0) return;

    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    const active = document.activeElement as HTMLElement | null;

    if (e.shiftKey) {
      if (!active || !confirmDialogRef.current.contains(active) || active === first) {
        e.preventDefault();
        last.focus();
      }
    } else if (!active || !confirmDialogRef.current.contains(active) || active === last) {
      e.preventDefault();
      first.focus();
    }
  };

  const handleRemove = (e: React.MouseEvent, slug: string) => {
    e.stopPropagation();
    removeHistoryItem(slug);
    loadHistory();
  };

  const confirmClearAll = () => {
    clearHistory();
    setShowConfirmClear(false);
    loadHistory();
  };

  return (
    <div className="space-y-6 animate-in fade-in duration-300">
      <div className="flex items-center justify-between gap-3 border-b border-lime-500/15 pb-4">
        <div className="flex items-center gap-3 min-w-0">
          <button
            type="button"
            onClick={onBack}
            aria-label="Quay lại trang trước"
            className="min-w-[44px] min-h-[44px] flex items-center justify-center p-2 rounded-xl bg-[#071307] border border-lime-500/20 text-[#cbe1c8] hover:text-lime-300 transition-colors cursor-pointer shrink-0"
          >
            <ArrowLeft className="w-4 h-4" />
          </button>
          <div className="min-w-0">
            <h1 className="text-xl sm:text-2xl font-black text-[#f4fbf0] tracking-tight flex items-center gap-2">
              <History className="w-6 h-6 text-lime-400 shrink-0" />
              <span className="truncate">Lịch Sử Xem Phim</span>
            </h1>
            <p className="text-xs text-[#9ab395] mt-0.5">
              Các bộ phim và tập phim bạn đã xem gần đây
            </p>
          </div>
        </div>

        {history.length > 0 && (
          <button
            type="button"
            onClick={() => setShowConfirmClear(true)}
            aria-label="Xóa toàn bộ lịch sử xem phim"
            className="min-h-[44px] min-w-[44px] flex items-center justify-center gap-1.5 px-3 py-1.5 rounded-xl bg-red-950/40 border border-red-500/25 text-red-300 hover:bg-red-900/60 text-xs font-bold transition-colors cursor-pointer shrink-0"
          >
            <Trash2 className="w-3.5 h-3.5" />
            <span className="hidden sm:inline">Xóa tất cả</span>
          </button>
        )}
      </div>

      {history.length === 0 ? (
        <div className="py-20 text-center bg-[#071307] rounded-3xl border border-lime-500/20 p-8 space-y-3 max-w-md mx-auto">
          <History className="w-12 h-12 text-[#9ab395] mx-auto opacity-40" />
          <h2 className="text-base font-bold text-[#f4fbf0]">
            Chưa có lịch sử xem phim
          </h2>
          <p className="text-xs text-[#9ab395]">
            Khi bạn xem bất kỳ bộ phim nào, tiến trình xem sẽ tự động được lưu lại tại đây.
          </p>
        </div>
      ) : (
        <div className="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4 gap-4">
          {history.map((item) => {
            const dateStr = new Date(item.timestamp).toLocaleDateString('vi-VN', {
              hour: '2-digit',
              minute: '2-digit',
              day: '2-digit',
              month: '2-digit',
            });

            return (
              <div
                key={item.slug}
                className="flex items-center gap-2 pr-2 rounded-2xl bg-[#071307] border border-lime-500/20 hover:border-lime-400/50 hover:bg-lime-950/20 transition-all group shadow-lg"
              >
                <button
                  type="button"
                  onClick={() => onWatch(item.slug, item.episodeSlug)}
                  aria-label={`Xem tiếp ${item.name}${item.episodeName ? `, ${item.episodeName}` : ''}`}
                  className="flex flex-1 min-w-0 items-center gap-3 p-3 text-left rounded-l-2xl focus-visible:outline focus-visible:outline-2 focus-visible:outline-lime-400 cursor-pointer"
                >
                  <div className="w-14 h-20 rounded-xl overflow-hidden bg-black/60 flex-shrink-0 border border-lime-500/20 relative">
                    <img
                      src={getImageUrl(item.posterUrl, 'w185')}
                      alt={item.name}
                      width={56}
                      height={80}
                      loading="lazy"
                      decoding="async"
                      className="w-full h-full object-cover group-hover:scale-105 transition-transform"
                      onError={(e) => {
                        (e.target as HTMLElement).style.display = 'none';
                      }}
                    />
                    <div className="absolute inset-0 bg-black/40 flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity">
                      <Play className="w-5 h-5 fill-lime-400 text-lime-400" />
                    </div>
                  </div>

                  <div className="flex-1 min-w-0 space-y-1">
                    <h2 className="text-xs font-bold text-[#f4fbf0] group-hover:text-lime-300 transition-colors line-clamp-1">
                      {item.name}
                    </h2>
                    {item.episodeName && (
                      <span className="inline-block px-2 py-0.5 rounded-md bg-lime-500/20 text-lime-300 border border-lime-500/30 text-xs font-extrabold">
                        {item.episodeName}
                      </span>
                    )}
                    <div className="flex items-center gap-1 text-xs text-[#9ab395] tabular-nums">
                      <Clock className="w-3 h-3 text-lime-400/80 shrink-0" />
                      <span>{dateStr}</span>
                    </div>
                  </div>
                </button>
                <button
                  type="button"
                  onClick={(e) => handleRemove(e, item.slug)}
                  aria-label={`Xóa ${item.name} khỏi lịch sử xem`}
                  className="min-w-[44px] min-h-[44px] flex items-center justify-center p-2 rounded-xl text-[#9ab395] hover:text-red-400 hover:bg-red-950/40 transition-colors cursor-pointer shrink-0"
                  title="Xóa khỏi lịch sử"
                >
                  <Trash2 className="w-4 h-4" />
                </button>
              </div>
            );
          })}
        </div>
      )}

      {/* Accessible Native `<dialog>` Confirmation replacing `window.confirm()` (`WEB-09`) */}
      {showConfirmClear && (
        <dialog
          ref={confirmDialogRef}
          aria-labelledby="history-clear-title"
          aria-describedby="history-clear-desc"
          onKeyDown={handleDialogKeyDown}
          onCancel={() => setShowConfirmClear(false)}
          onClick={(e) => {
            if (e.target === e.currentTarget) setShowConfirmClear(false);
          }}
          className="fixed inset-0 z-50 w-screen h-screen max-w-none max-h-none m-0 border-0 flex items-center justify-center p-4 bg-black/80 backdrop-blur-sm"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-sm rounded-2xl bg-[#0a170a] border border-lime-500/25 p-5 space-y-4 text-[#f4fbf0] shadow-2xl"
          >
            <h2 id="history-clear-title" className="text-base font-extrabold">
              Xóa toàn bộ lịch sử xem phim?
            </h2>
            <p id="history-clear-desc" className="text-xs text-[#9ab395] leading-relaxed">
              Toàn bộ danh sách phim đã xem gần đây và mốc thời gian xem dở trên trình duyệt này sẽ được xóa sạch.
            </p>
            <div className="flex items-center justify-end gap-2.5 pt-1">
              <button
                type="button"
                onClick={() => setShowConfirmClear(false)}
                className="min-h-[44px] min-w-[44px] px-4 py-2 rounded-xl bg-white/10 hover:bg-white/15 text-xs font-bold text-[#cbe1c8] cursor-pointer"
              >
                Giữ lại
              </button>
              <button
                type="button"
                onClick={confirmClearAll}
                className="min-h-[44px] min-w-[44px] px-4 py-2 rounded-xl bg-red-600 hover:bg-red-500 text-xs font-extrabold text-white cursor-pointer"
              >
                Xóa tất cả
              </button>
            </div>
          </div>
        </dialog>
      )}
    </div>
  );
};
