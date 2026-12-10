import assert from 'node:assert/strict';
import { quote_0001, quote_0094, quote_0300 } from './catalog.mjs';

assert.equal(quote_0001(3, 10, 'harbor'), 32);
assert.equal(quote_0094(2, 4, 'ridge'), 12);
assert.equal(quote_0300(0, 10, 'coast'), 6);
console.log('catalog smoke tests passed');
