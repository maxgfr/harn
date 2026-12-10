import { getUser } from './users.mjs';
export function greeting(id) {
  return `Hello, ${getUser(id)?.name ?? 'guest'}!`;
}
