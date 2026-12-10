import { fetchUser } from './users.mjs';
export function isAdmin(id) {
  return fetchUser(id)?.role === 'admin';
}
