import { Component, ErrorInfo, ReactNode } from 'react';
import { AlertCircle, RefreshCw } from 'lucide-react';
import {
  CHUNK_RELOAD_KEY,
  isChunkLoadError,
  recoverFromStaleChunk,
} from '../utils/chunkRecovery';

interface Props {
  children: ReactNode;
  fallbackTitle?: string;
  onReset?: () => void;
}

interface State {
  hasError: boolean;
  error: Error | null;
}

export class ErrorBoundary extends Component<Props, State> {
  public state: State = {
    hasError: false,
    error: null,
  };

  public static getDerivedStateFromError(error: Error): State {
    return { hasError: true, error };
  }

  public componentDidCatch(error: Error, errorInfo: ErrorInfo) {
    console.error('ErrorBoundary caught an error:', error, errorInfo);
    if (isChunkLoadError(error)) {
      recoverFromStaleChunk();
    }
  }

  private handleReset = () => {
    if (isChunkLoadError(this.state.error)) {
      try {
        sessionStorage.removeItem(CHUNK_RELOAD_KEY);
      } catch {
        // ignore private storage restrictions
      }
      window.location.reload();
      return;
    }
    this.setState({ hasError: false, error: null });
    if (this.props.onReset) {
      this.props.onReset();
    }
  };

  public render() {
    if (this.state.hasError) {
      const isChunkError = isChunkLoadError(this.state.error);
      return (
        <div className="rounded-2xl border border-red-500/30 bg-[#0d0707] p-8 text-center text-white space-y-4 max-w-lg mx-auto my-8">
          <div className="w-12 h-12 rounded-full bg-red-500/10 border border-red-500/30 flex items-center justify-center mx-auto text-red-400">
            <AlertCircle className="w-6 h-6" />
          </div>
          <h3 className="text-base font-bold text-red-300">
            {isChunkError
              ? 'Ứng dụng vừa cập nhật phiên bản mới'
              : this.props.fallbackTitle || 'Đã xảy ra lỗi khi tải trình phát'}
          </h3>
          <p className="text-xs text-stone-400 line-clamp-2">
            {isChunkError
              ? 'Vui lòng bấm tải lại để nhận bản mới nhất.'
              : this.state.error?.message ||
                'Vui lòng bấm tải lại hoặc chuyển tập phim khác.'}
          </p>
          <button
            onClick={this.handleReset}
            className="inline-flex items-center gap-2 px-4 py-2 rounded-xl bg-lime-500 hover:bg-lime-400 text-black font-bold text-xs transition-colors"
          >
            <RefreshCw className="w-3.5 h-3.5" />
            <span>{isChunkError ? 'Tải lại trang' : 'Thử lại'}</span>
          </button>
        </div>
      );
    }

    return this.props.children;
  }
}
