import type { SearchToolMatch, SearchToolMatchInput, SearchToolPlugin } from './types';
import { jsonFormatterPlugin } from './jsonFormatterPlugin';
import { base64Plugin } from './base64Plugin';

const registeredPlugins: SearchToolPlugin[] = [jsonFormatterPlugin, base64Plugin];

export function registerSearchToolPlugin(plugin: SearchToolPlugin): void {
  const existingIndex = registeredPlugins.findIndex((item) => item.id === plugin.id);
  if (existingIndex >= 0) {
    registeredPlugins[existingIndex] = plugin;
    return;
  }
  registeredPlugins.push(plugin);
}

export function getSearchToolPlugins(): readonly SearchToolPlugin[] {
  return registeredPlugins;
}

export function getSearchToolPluginById(id: string): SearchToolPlugin | undefined {
  return registeredPlugins.find((item) => item.id === id);
}

export function findPasteCapturingPlugin(rawText: string): SearchToolPlugin | null {
  for (const plugin of registeredPlugins) {
    if (plugin.shouldCapturePaste?.(rawText)) {
      return plugin;
    }
  }
  return null;
}

export function matchSearchTool(input: SearchToolMatchInput): SearchToolMatch | null {
  for (const plugin of registeredPlugins) {
    const matched = plugin.match(input);
    if (matched) return matched;
  }
  return null;
}
