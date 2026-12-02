'use strict';

// The Voice room page in the main window. The room itself is a separate document in the frame, so
// it can be given the microphone and the live voice connection without widening anything here.
(() => {
  const frame = document.getElementById('voice-frame');

  // The room loads the first time the page opens, so the microphone is never touched before then.
  window.openVoicePage = () => {
    if (!frame.getAttribute('src')) frame.setAttribute('src', '/voice');
  };

  // Leaving the page ends the conversation: the room stops listening and its microphone is released.
  window.leaveVoicePage = () => {
    if (frame.contentWindow && frame.getAttribute('src')) frame.contentWindow.postMessage({ type: 'voice-stop' }, location.origin);
  };

  window.addEventListener('message', event => {
    if (event.origin !== location.origin || event.source !== frame.contentWindow || !event.data) return;
    if (event.data.type === 'open-page' && event.data.page === 'settings') navigate('settings');
  });
})();
