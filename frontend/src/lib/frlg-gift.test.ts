import { describe, expect, it } from 'vitest';
import routes from '../../../crates/frlg_automation/src/flow/routes/gift.rs?raw';
import { frlgGift } from './frlg-gift';

describe('领取类定点', () => {
  it('与后端路线表的名单一致，野生和其他定点不算', () => {
    const listed = [...routes.matchAll(/^const ([A-Z]+): Route = /gm)].map((m) => m[1][0] + m[1].slice(1).toLowerCase());
    expect(listed).toHaveLength(13);
    const at = (method: string, name: string) => ['Fossil', 'Gift', 'GameCorner'].filter((category) => frlgGift({ method, category, pokemon: name }));
    for (const name of listed) {
      expect(at('Static 1', name), name).toHaveLength(1);
      expect(at('Wild 1', name), name).toHaveLength(0);
    }
    for (const name of ['Togepi', 'Pinsir', 'Bulbasaur']) expect(at('Static 1', name), name).toHaveLength(0);
  });
});
