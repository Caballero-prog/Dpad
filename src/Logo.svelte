<!-- The mark and the name (docs/logo/dpad-mark.svg); as big as the text. -->
<span class="logo">
  <svg viewBox="0 0 64 64" aria-hidden="true">
    <path
      class="cross"
      d="M28 10h8a4 4 0 0 1 4 4v10h10a4 4 0 0 1 4 4v8a4 4 0 0 1 -4 4h-10v10a4 4 0 0 1 -4 4h-8a4 4 0 0 1 -4 -4v-10h-10a4 4 0 0 1 -4 -4v-8a4 4 0 0 1 4 -4h10v-10a4 4 0 0 1 4 -4z"
    />
    <path class="arm" d="M40 24h10a4 4 0 0 1 4 4v8a4 4 0 0 1 -4 4h-10z" />
  </svg>
  Dpad
</span>

<style>
  .logo {
    display: flex;
    align-items: center;
    gap: 0.23em;
    font-weight: 700;
    line-height: 1.3;
    color: var(--logo);
  }

  svg {
    width: 1.3em;
  }

  .cross {
    fill: var(--logo);
  }

  .arm {
    fill: var(--accent);
  }
</style>
