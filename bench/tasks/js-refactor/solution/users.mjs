const users = new Map([
  [1, { id: 1, name: 'Ada', active: true, role: 'admin' }],
  [2, { id: 2, name: 'Lin', active: false, role: 'member' }],
]);

export function fetchUser(id) {
  const user = users.get(id);
  return user ? { ...user } : null;
}
