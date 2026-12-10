const button = document.querySelector('#copy');
if (navigator.clipboard) {
  button.hidden = false;
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(document.querySelector('#install').textContent);
      button.textContent = 'Copied';
      document.querySelector('#feedback').textContent = 'Install command copied.';
    } catch {
      document.querySelector('#feedback').textContent = 'Select the install command to copy it manually.';
      button.textContent = 'Select text';
      const range = document.createRange();
      range.selectNodeContents(document.querySelector('#install'));
      window.getSelection().removeAllRanges();
      window.getSelection().addRange(range);
    }
  });
}
