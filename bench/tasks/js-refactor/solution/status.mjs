import { fetchUser } from './users.mjs';
export function status(id) {
  const user = fetchUser(id);
  return !user ? 'missing' : user.active ? 'active' : 'inactive';
}
