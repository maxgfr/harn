import { getUser } from './users.mjs';
export function profile(id) {
  const user = getUser(id);
  return user ? user.name : 'Unknown';
}
