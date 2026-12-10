import { getUser } from './users.mjs';
export function status(id) {
  const user = getUser(id);
  return !user ? 'missing' : user.active ? 'active' : 'inactive';
}
