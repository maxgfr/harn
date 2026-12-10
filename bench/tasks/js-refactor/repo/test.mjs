import assert from 'node:assert/strict';
import { profile } from './profile.mjs';
import { isAdmin } from './access.mjs';
import { status } from './status.mjs';
import { greeting } from './greeting.mjs';

assert.equal(profile(1), 'Ada');
assert.equal(profile(9), 'Unknown');
assert.equal(isAdmin(1), true);
assert.equal(isAdmin(2), false);
assert.equal(isAdmin(9), false);
assert.equal(status(1), 'active');
assert.equal(status(2), 'inactive');
assert.equal(status(9), 'missing');
assert.equal(greeting(2), 'Hello, Lin!');
assert.equal(greeting(9), 'Hello, guest!');
console.log('All tests passed');
