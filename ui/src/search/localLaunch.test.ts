import { describe, expect, it } from 'vitest';
import { isLocalLaunch, matchLaunch, prioritizeLaunch } from './localLaunch';

const editor = { name: 'Editor', keyword: 'Edit', path: 'D:\\工具\\App.EXE' };
const other = { name: 'edit.txt', path: 'D:\\edit.txt', isDirectory: false };

describe('local launch', () => {
  it('accepts only local executables and shortcuts with nonempty labels', () => {
    expect(isLocalLaunch(editor)).toBe(true);
    expect(isLocalLaunch({ ...editor, path: 'C:\\My App.lnk' })).toBe(true);
    for (const path of ['https://example.com/test.exe', 'foo.exe', 'C:\\script.cmd']) {
      expect(isLocalLaunch({ ...editor, path })).toBe(false);
    }
    expect(isLocalLaunch({ ...editor, keyword: '  ' })).toBe(false);
  });

  it('keeps ordinary ordering unless the entire trimmed keyword matches', () => {
    const results = [other];
    for (const query of ['', 'edi', 'edit more']) {
      expect(prioritizeLaunch(results, matchLaunch([editor], query))).toBe(results);
    }
    expect(matchLaunch([editor], ' EDIT ')).toBe(editor);
  });

  it('pins the alias once, including before file results arrive', () => {
    const duplicate = { ...other, path: editor.path.toLowerCase() };
    expect(prioritizeLaunch([], editor)[0]).toMatchObject({ name: 'Editor', path: editor.path });
    expect(prioritizeLaunch([other, duplicate], editor).map(item => item.path))
      .toEqual([editor.path, other.path]);
  });
});
