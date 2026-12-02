(() => {
  const steps = [
    {
      title: 'Connect your study model',
      instructions: 'Choose a hosted model and add its key, or connect a local model. The selected connection will answer questions and create practice material from your sources.',
      scene: 'connect', alt: 'A model connection linked to the study workspace.',
      action: 'Open Models', page: 'settings',
    },
    {
      title: 'Bring in your course material',
      instructions: 'Import a PDF, slide deck or screenshot, or paste your notes. Review the extracted text and save it as a source before you start studying.',
      scene: 'notes', alt: 'Course documents collected into a notebook.',
      action: 'Open My notes', page: 'notes',
    },
    {
      title: 'Test what you remember',
      instructions: 'Choose your sources, question format and test length. Answer one question at a time, retry close answers and return to the topics on your review list.',
      scene: 'practice', alt: 'A practice question with answer choices and feedback.',
      action: 'Open Practice test', page: 'quiz',
    },
    {
      title: 'Make a study set',
      instructions: 'Turn a saved source into flashcards, an illustrated study guide or a memory song. Choose the style, then reopen the finished material from your library.',
      scene: 'materials', alt: 'A diagram and flashcards generated from the same notes.',
      action: 'Open Study materials', page: 'materials',
    },
  ];
  const get = id => document.getElementById(id);
  const panel = get('workspace-guide');
  const launcher = get('workspace-guide-toggle');
  const chapters = [...panel.querySelectorAll('[data-guide-step]')];
  const preferenceButton = get('guide-preference');
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
  let stepIndex = 0;
  let savedVisible;
  let saving = false;
  // Until the learner opens, closes or steps through the tour themselves, it follows the app:
  // open on the step that is next while something is still missing, folded away once a model is
  // ready and at least one note exists.
  let touched = false;
  let stepChosen = false;
  const skipButton = get('guide-skip');
  const ready = () => Boolean(window.hasReadyModel?.()) && Boolean(app.state?.sources.length);
  const rightStep = () => (!window.hasReadyModel?.() ? 0 : !app.state?.sources.length ? 1 : 2);

  function renderControls() {
    launcher.disabled = saving;
    get('guide-back').disabled = stepIndex === 0 || saving;
    get('guide-next').disabled = saving;
    get('guide-next-label').textContent = stepIndex === steps.length - 1 ? 'Finish tour' : 'Next step';
    preferenceButton.disabled = saving;
    skipButton.disabled = saving;
    preferenceButton.textContent = savedVisible ? 'Hide guide on startup' : 'Show guide on startup';
  }

  function showStep(index, announce = true) {
    if (saving || index < 0 || index >= steps.length) return;
    stepIndex = index;
    const step = steps[index];
    const image = get('guide-image');
    const progress = `Step ${index + 1} of ${steps.length}`;
    get('guide-position').textContent = progress;
    get('guide-step-title').textContent = step.title;
    get('guide-description').textContent = step.instructions;
    get('guide-destination-label').textContent = step.action;
    image.alt = step.alt;
    image.src = `/guide-art/${step.scene}.svg`;
    chapters.forEach((button, position) => {
      if (position === index) button.setAttribute('aria-current', 'step');
      else button.removeAttribute('aria-current');
    });
    renderControls();
    if (!announce) return;
    get('guide-announcement').textContent = `${progress}. ${step.title}.`;
    if (image.animate && !reducedMotion.matches && !document.body.classList.contains('motion-off')) {
      image.getAnimations().forEach(animation => animation.cancel());
      image.animate(
        [{opacity: .55, transform: 'translateY(5px)'}, {opacity: 1, transform: 'translateY(0)'}],
        {duration: 220, easing: 'ease-out'},
      );
    }
  }

  function setExpanded(open, focus = false) {
    panel.hidden = !open;
    launcher.setAttribute('aria-expanded', String(open));
    get('guide-launch-label').textContent = open ? 'Collapse workspace guide' : 'Workspace guide';
    if (open) showStep(stepChosen ? stepIndex : rightStep(), false);
    if (focus && !get('page-study').hidden) {
      (open ? get('guide-step-title') : launcher).focus();
    }
  }

  async function saveVisibility(visible) {
    if (saving) return;
    saving = true;
    get('guide-error').textContent = '';
    renderControls();
    try {
      if (visible !== savedVisible) {
        const result = await api('/api/guide-preference', {
          method: 'POST', body: JSON.stringify({visible}),
        });
        if (result.guide_visible !== visible) throw new Error('The startup preference could not be confirmed. Try again.');
        savedVisible = result.guide_visible;
        if (app.state) app.state.guide_visible = savedVisible;
      }
      if (!visible) {
        stepIndex = 0;
        touched = true;
        setExpanded(false);
      }
      get('guide-announcement').textContent = visible
        ? 'The guide will open on Home at startup.'
        : 'Guide hidden at startup. Select Workspace guide to reopen it.';
    } catch (error) {
      get('guide-error').textContent = error.message || 'Could not save your guide preference. Try again.';
    } finally {
      saving = false;
      renderControls();
      if (panel.hidden && !get('page-study').hidden) launcher.focus();
    }
  }

  function followApp() {
    if (savedVisible === undefined || !window.modelsKnown?.()) return;
    if (!touched) setExpanded(savedVisible && !ready());
    if (!panel.hidden && !stepChosen) showStep(rightStep(), false);
  }
  window.renderHomeGuide = visible => {
    if (saving || savedVisible === visible) return;
    savedVisible = visible;
    launcher.hidden = false;
    renderControls();
    followApp();
  };
  window.updateGuide = followApp;
  launcher.addEventListener('click', () => { touched = true; setExpanded(panel.hidden, true); });
  skipButton.addEventListener('click', () => saveVisibility(false));
  preferenceButton.addEventListener('click', () => saveVisibility(!savedVisible));
  get('guide-step-title').tabIndex = -1;
  get('guide-back').addEventListener('click', () => { touched = stepChosen = true; showStep(stepIndex - 1); });
  get('guide-next').addEventListener('click', () => {
    touched = stepChosen = true;
    if (stepIndex === steps.length - 1) saveVisibility(false);
    else showStep(stepIndex + 1);
  });
  get('guide-destination').addEventListener('click', () => navigate(steps[stepIndex].page));
  chapters.forEach((button, index) => {
    button.addEventListener('click', () => { touched = stepChosen = true; showStep(index); });
    button.addEventListener('keydown', event => {
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || saving) return;
      const target = {ArrowLeft: Math.max(0, index - 1), ArrowRight: Math.min(steps.length - 1, index + 1), Home: 0, End: steps.length - 1}[event.key];
      if (target === undefined) return;
      event.preventDefault();
      chapters[target].focus();
      touched = stepChosen = true;
      showStep(target);
    });
  });
})();
