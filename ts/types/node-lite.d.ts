// Немного объявлений Node для редактора — чтобы не ставить @types/node (у шаблона нет зависимостей).
// Только то, чем пользуются примеры и MCP-сервер. Node сам этот файл не читает.
declare const process: {
  argv: string[];
  env: Record<string, string | undefined>;
  exitCode: number | undefined;
  exit(code?: number): never;
  on(event: 'SIGINT' | 'SIGTERM' | 'exit', fn: () => void): void;
  stdout: { write(s: string): boolean };
  stderr: { write(s: string): boolean };
  stdin: {
    setEncoding(enc: string): void;
    on(event: 'data', fn: (chunk: string) => void): void;
    on(event: 'end' | 'close', fn: () => void): void;
    resume(): void;
  };
};
