import { fetchUser } from './users.mjs';
export function greeting(id) {
  return `Hello, ${fetchUser(id)?.name ?? 'guest'}!`;
}
