package org.tapirscan;

/**
 * The parts of a GS1 Composite read. The text starts with the linear symbol's element
 * string, {@code linearLength} characters long; the 2D component's element string follows.
 */
public record Composite(Format linearFormat, long linearLength) {}
